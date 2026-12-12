use crate::adapters::raw_bytes::lower_raw_bytes;
use crate::ir::{Domain, Instr, Op, Program};
use crate::wire::WireAllocator;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BankTransfer {
    pub transaction_id: String,
    pub timestamp_utc: String,
    pub channel: String,
    pub sender_account: String,
    pub sender_name: String,
    pub sender_bank: String,
    pub receiver_account: String,
    pub receiver_name: String,
    pub receiver_bank: String,
    pub amount_idr: u64,
    pub fee_idr: u64,
    pub currency: String,
    pub note: String,
    pub nonce: String,
    pub pin_hash: String,
    pub device_id: String,
}

impl BankTransfer {
    /// Convenience: parse the example JSON shape used in examples/bank_transfer/transaction.json.
    pub fn from_example_json(value: &serde_json::Value) -> Option<Self> {
        let sender = value.get("sender")?;
        let receiver = value.get("receiver")?;
        let amount = value.get("amount")?;
        let fee = value.get("fee")?;
        let auth = value.get("auth")?;
        Some(Self {
            transaction_id: value.get("transaction_id")?.as_str()?.to_string(),
            timestamp_utc: value.get("timestamp_utc")?.as_str()?.to_string(),
            channel: value.get("channel")?.as_str()?.to_string(),
            sender_account: sender.get("account_id")?.as_str()?.to_string(),
            sender_name: sender.get("account_name")?.as_str()?.to_string(),
            sender_bank: sender.get("bank_code")?.as_str()?.to_string(),
            receiver_account: receiver.get("account_id")?.as_str()?.to_string(),
            receiver_name: receiver.get("account_name")?.as_str()?.to_string(),
            receiver_bank: receiver.get("bank_code")?.as_str()?.to_string(),
            amount_idr: amount.get("value")?.as_u64()?,
            fee_idr: fee.get("value")?.as_u64()?,
            currency: amount.get("currency")?.as_str()?.to_string(),
            note: value.get("note").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            nonce: value.get("nonce")?.as_str()?.to_string(),
            pin_hash: auth.get("pin_hash")?.as_str()?.to_string(),
            device_id: auth.get("device_id")?.as_str()?.to_string(),
        })
    }

    pub fn canonical_bytes(&self) -> Vec<u8> {
        // Stable JSON encoding for hashing/packing.
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// Domain adaptor for bank transfer.
/// - Data movement / amount arithmetic metadata -> SS
/// - Comparisons / authorization checks -> GC
/// - Ends with REVEAL_MAC boundary
pub fn lower_bank_transfer(tx: &BankTransfer) -> Program {
    let mut p = Program::new();
    let mut wires = WireAllocator::default();
    let batch_id: u16 = 0;

    // 1) Load sensitive identifiers (SS = data movement)
    for (i, field) in [
        tx.transaction_id.as_bytes(),
        tx.sender_account.as_bytes(),
        tx.receiver_account.as_bytes(),
        tx.nonce.as_bytes(),
        tx.device_id.as_bytes(),
    ]
    .iter()
    .enumerate()
    {
        let mut sub = lower_raw_bytes(field, batch_id);
        // retag domain as SS for pure data movement except final reveal placeholder
        for ins in &mut sub.instrs {
            if !matches!(ins.op, Op::RevealMac | Op::BatchBegin | Op::BatchEnd) {
                ins.domain = Domain::Ss;
                ins.arg0 = ins.arg0 ^ ((i as u16) << 8); // tiny domain tag for demo
            }
        }
        // drop the raw_bytes terminal RevealMac; we'll add one at end
        sub.instrs.retain(|ins| !matches!(ins.op, Op::RevealMac));
        p.extend(sub.instrs);
    }

    // 2) Amount arithmetic (SS)
    let amount_wire = wires.alloc();
    let fee_wire = wires.alloc();
    let total_wire = wires.alloc();
    p.push(Instr::new(Op::Load, Domain::Ss, batch_id, amount_wire, (tx.amount_idr & 0xFFFF) as u16));
    p.push(Instr::new(Op::Load, Domain::Ss, batch_id, fee_wire, (tx.fee_idr & 0xFFFF) as u16));
    p.push(Instr::new(Op::Add, Domain::Ss, batch_id, total_wire, amount_wire));

    // 3) Authorization / integrity checks (GC)
    let digest = Sha256::digest(tx.canonical_bytes());
    for i in 0..4u16 {
        let off = (i as usize) * 2;
        let val = u16::from_le_bytes([digest[off], digest[off + 1]]);
        let w = wires.alloc();
        p.push(Instr::new(Op::CmpEq, Domain::Gc, batch_id, w, val));
        wires.release(w);
    }

    // 4) PIN hash presence check placeholder (GC compare)
    let pin_wire = wires.alloc();
    let pin_prefix = u16::from_str_radix(tx.pin_hash.get(0..4).unwrap_or("0000"), 16).unwrap_or(0);
    p.push(Instr::new(Op::CmpEq, Domain::Gc, batch_id, pin_wire, pin_prefix));

    // Release wires (liveness)
    wires.release(amount_wire);
    wires.release(fee_wire);
    wires.release(total_wire);
    wires.release(pin_wire);

    // 5) MAC boundary
    p.push(Instr::new(Op::RevealMac, Domain::Gc, batch_id, 0, 0));
    p
}
