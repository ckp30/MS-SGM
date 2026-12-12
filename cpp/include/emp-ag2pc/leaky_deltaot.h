#ifndef LEAKY_DELTA_OT_H__
#define LEAKY_DELTA_OT_H__
#include <emp-ot/emp-ot.h>
#include <cstdlib>
#include <cstdio>
#include <cstring>
#include <string>
#include <mutex>

namespace emp {
#ifdef __GNUC__
	#ifndef __clang__
		#pragma GCC push_options
		#pragma GCC optimize ("unroll-loops")
	#endif
#endif

template<typename T>
class LeakyDeltaOT: public IKNP<T> { public:
	bool use_ferret = false;
	FerretCOT<T>* ferret = nullptr;
	T* my_io = nullptr;
	block ferret_seed = zero_block;
	bool has_seed = false;
	T** ios_arr = nullptr;
	bool owns_ferret = false;

	static bool env_flag(const char* k) {
		const char* v = std::getenv(k);
		return v && std::string(v) == "1";
	}
	static bool parse_seed_hex(const char* hex, block& out) {
		if(!hex) return false;
		size_t n = std::strlen(hex);
		if(n < 32) return false;
		uint8_t buf[16] = {0};
		for(size_t i=0;i<16;i++) { unsigned int v=0; if(std::sscanf(hex + i*2, "%2x", &v) != 1) return false; buf[i]=(uint8_t)v; }
		out = makeBlock(((uint64_t*)buf)[1], ((uint64_t*)buf)[0]);
		return true;
	}

	LeakyDeltaOT(T * io, bool use_ferret_mode = false): IKNP<T>(io, false){
		this->my_io = io;
		this->use_ferret = use_ferret_mode || env_flag("MS_SGM_USE_FERRET_OT");
		const char* seed_hex = std::getenv("MS_SGM_OT_SEED_HEX");
		has_seed = parse_seed_hex(seed_hex, ferret_seed);
	}

	~LeakyDeltaOT() {
		if(owns_ferret && ferret) { delete ferret; ferret = nullptr; }
		if(ios_arr) { delete[] ios_arr; ios_arr = nullptr; }
	}

	// Shared FerretCOT per family (one sender family, one receiver family).
	static FerretCOT<T>*& shared_sender_ferret() { static FerretCOT<T>* p=nullptr; return p; }
	static FerretCOT<T>*& shared_recver_ferret() { static FerretCOT<T>* p=nullptr; return p; }
	static std::mutex& sender_mtx() { static std::mutex m; return m; }
	static std::mutex& recver_mtx() { static std::mutex m; return m; }
	static block& shared_sender_delta() { static block d = zero_block; return d; }
	static bool& sender_delta_set() { static bool v=false; return v; }
	static T*& shared_sender_io() { static T* p=nullptr; return p; }
	static T*& shared_recver_io() { static T* p=nullptr; return p; }

	void ensure_ferret_primary(bool sender, const bool* in_s=nullptr) {
		if(!this->use_ferret || ferret) return;
		ios_arr = new T*[1];
		ios_arr[0] = this->my_io;
		ferret = new FerretCOT<T>(sender ? ALICE : BOB, 1, ios_arr, true, false, ferret_b13, "");
		owns_ferret = true;
		std::fprintf(stderr, "[ms-sgm-fpre] Ferret OT backend requested (seed=%s role=%s) [primary]\n", has_seed?"present":"none", sender?"sender":"recver");
		std::fprintf(stderr, "[ms-sgm-fpre] setup start role=%s\n", sender?"sender":"recver");
		if(sender) {
			block delta = zero_block;
			if(in_s != nullptr) {
				delta = bool_to_block((bool*)in_s);
			} else {
				PRG prg; prg.random_block(&delta);
				block oneb = makeBlock(0xFFFFFFFFFFFFFFFFLL,0xFFFFFFFFFFFFFFFELL);
				delta = (delta & oneb) ^ makeBlock(0ULL, 0x1ULL);
			}
			this->Delta = delta;
			if(has_seed) ferret->setup(delta, "", nullptr, ferret_seed);
			else ferret->setup(delta, "", nullptr);
			this->Delta = ferret->Delta;
		} else {
			if(has_seed) ferret->setup("", nullptr, ferret_seed);
			else ferret->setup("", nullptr);
		}
		this->setup = true;
		std::fprintf(stderr, "[ms-sgm-fpre] setup done role=%s\n", sender?"sender":"recver");
	}

	void setup_send(const bool* in_s = nullptr, block * in_k0 = nullptr) {
		if(this->use_ferret) {
			if(in_k0 == nullptr) {
				ensure_ferret_primary(true, in_s);
				shared_sender_ferret() = this->ferret;
				shared_sender_io() = this->my_io;
				shared_sender_delta() = this->Delta;
				sender_delta_set() = true;
				if(in_s != nullptr) memcpy(this->s, in_s, 128);
				PRG prg; prg.random_block(this->k0, 128);
			} else {
				// secondary: reuse shared FerretCOT (same correlation family)
				this->ferret = shared_sender_ferret();
				this->owns_ferret = false;
				this->Delta = sender_delta_set() ? shared_sender_delta() : this->Delta;
				memcpy(this->k0, in_k0, 128*sizeof(block));
				if(in_s != nullptr) memcpy(this->s, in_s, 128);
				this->setup = true;
			}
			return;
		}
		IKNP<T>::setup_send(in_s, in_k0);
	}

	void setup_recv(block * in_k0 = nullptr, block * in_k1 =nullptr) {
		if(this->use_ferret) {
			if(in_k0 == nullptr) {
				ensure_ferret_primary(false, nullptr);
				shared_recver_ferret() = this->ferret;
				shared_recver_io() = this->my_io;
				PRG prg; prg.random_block(this->k0, 128); prg.random_block(this->k1, 128);
			} else {
				this->ferret = shared_recver_ferret();
				this->owns_ferret = false;
				memcpy(this->k0, in_k0, 128*sizeof(block));
				if(in_k1 != nullptr) memcpy(this->k1, in_k1, 128*sizeof(block));
				this->setup = true;
			}
			return;
		}
		IKNP<T>::setup_recv(in_k0, in_k1);
	}

	void send_cot(block * data, int64_t length) override {
		if(this->use_ferret && ferret) {
			std::lock_guard<std::mutex> lk(sender_mtx());
			ferret->send_cot(data, length);
			return;
		}
		IKNP<T>::send_cot(data, length);
	}
	void recv_cot(block* data, const bool * b, int64_t length) override {
		if(this->use_ferret && ferret) {
			std::lock_guard<std::mutex> lk(recver_mtx());
			ferret->recv_cot(data, b, length);
			return;
		}
		IKNP<T>::recv_cot(data, b, length);
	}
	
	void send_dot(block * data, int length) {
		this->send_cot(data, length);
		if(this->use_ferret && ferret) {
			if(shared_sender_io()) shared_sender_io()->flush();
			else this->io->flush();
		} else this->io->flush();
		block one = makeBlock(0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFE);
		for (int i = 0; i < length; ++i) {
			data[i] = data[i] & one;
		}
	}
	void recv_dot(block* data, int length) {
		bool * b = new bool[length];
		this->prg.random_bool(b, length);
		this->recv_cot(data, b, length);
		if(this->use_ferret && ferret) {
			if(shared_recver_io()) shared_recver_io()->flush();
			else this->io->flush();
		} else this->io->flush();
		block ch[2];
		ch[0] = zero_block;
		ch[1] = makeBlock(0, 1);
		block one = makeBlock(0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFE);
		for (int i = 0; i < length; ++i) {
			data[i] = (data[i] & one) ^ ch[b[i]];
		}
		delete[] b;
	}
};

#ifdef __GNUC__
	#ifndef __clang__
		#pragma GCC pop_options
	#endif
#endif
}
#endif// LEAKY_DELTA_OT_H__
