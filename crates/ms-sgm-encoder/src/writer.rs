use crate::ir::WIRE_BUFFER_SIZE;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

pub fn write_msgm<W: Write>(mut w: W, blocks: &[[u8; WIRE_BUFFER_SIZE]]) -> io::Result<()> {
    for b in blocks {
        w.write_all(b)?;
    }
    w.flush()
}

pub fn write_msgm_file<P: AsRef<Path>>(path: P, blocks: &[[u8; WIRE_BUFFER_SIZE]]) -> io::Result<()> {
    let mut f = File::create(path)?;
    write_msgm(&mut f, blocks)
}
