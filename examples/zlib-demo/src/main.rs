//! Calls upstream's verified zlib from Rust, and checks it against an independent zlib.

use std::io::{Read, Write};

// The wrappers that cargo-rattle wrote for the exports of rattle/zlib_ffi.
mod verified {
    include!(concat!(env!("OUT_DIR"), "/rattle/zlib_ffi.rs"));
}

#[derive(Debug, PartialEq)]
enum Error {
    Invalid,
    TooSmall,
}

fn compress(data: &[u8], level: u8) -> Vec<u8> {
    let mut out = vec![0; verified::zlib_compress_bound(data.len())];
    let len = verified::zlib_compress(data, level, &mut out);
    assert_ne!(len, 0, "the buffer has the room that the bound asks for");
    out.truncate(len);
    out
}

fn decompress(stream: &[u8], room: usize) -> Result<Vec<u8>, Error> {
    let mut out = vec![0; room];
    match verified::zlib_decompress(stream, &mut out) {
        usize::MAX => Err(Error::Invalid),
        len if len == usize::MAX - 1 => Err(Error::TooSmall),
        len => {
            out.truncate(len);
            Ok(out)
        }
    }
}

fn main() {
    let mut text = Vec::new();
    for line in 0..2000 {
        writeln!(text, "line {line}: the quick brown fox jumps over the lazy dog").unwrap();
    }

    for level in [0, 1, 6, 10] {
        let stream = compress(&text, level);
        assert_eq!(decompress(&stream, text.len()).as_deref(), Ok(text.as_slice()));

        // An independent decoder reads what the verified encoder wrote.
        let mut other = Vec::new();
        flate2::read::ZlibDecoder::new(stream.as_slice()).read_to_end(&mut other).unwrap();
        assert_eq!(other, text);
        println!("level {level:>2}: {} bytes -> {} bytes, round trip ok", text.len(), stream.len());
    }

    // The verified decoder reads what an independent encoder wrote.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&text).unwrap();
    let theirs = encoder.finish().unwrap();
    assert_eq!(decompress(&theirs, text.len()).as_deref(), Ok(text.as_slice()));
    println!("a stream from another zlib ({} bytes) decodes to the same text", theirs.len());

    let stream = compress(&text, 6);
    assert_eq!(decompress(&stream, text.len() - 1), Err(Error::TooSmall));
    let mut damaged = stream.clone();
    damaged[stream.len() / 2] ^= 0x55;
    // The contract lets a stream that isn't valid be reported either way.
    assert!(decompress(&damaged, text.len()).is_err());
    assert_eq!(decompress(b"not zlib", 100), Err(Error::Invalid));
    assert_eq!(decompress(&compress(b"", 6), 0), Ok(Vec::new()));
    println!("a short buffer, a damaged stream and an empty input are each handled");
}
