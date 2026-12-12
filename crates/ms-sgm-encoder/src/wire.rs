/// Simple wire allocator with recycling.
/// This is a lightweight liveness allocator: callers can release wires when a
/// value is no longer needed so the same wire slot can be reused (O(1) buffer).
#[derive(Debug, Clone)]
pub struct WireAllocator {
    next: u16,
    free: Vec<u16>,
    max: u16,
}

impl WireAllocator {
    pub fn new(max: u16) -> Self {
        Self { next: 0, free: Vec::new(), max }
    }

    pub fn alloc(&mut self) -> u16 {
        if let Some(w) = self.free.pop() {
            return w;
        }
        let w = self.next;
        if w == self.max {
            // Saturate: reuse last slot (best-effort); real compiler should plan liveness.
            return self.max.saturating_sub(1);
        }
        self.next = self.next.saturating_add(1);
        w
    }

    pub fn release(&mut self, wire: u16) {
        self.free.push(wire);
    }

    pub fn reset(&mut self) {
        self.next = 0;
        self.free.clear();
    }
}

impl Default for WireAllocator {
    fn default() -> Self {
        // Conservative default for 64KB wire buffer addressing.
        Self::new(4096)
    }
}
