use flate2::{Compression, write::ZlibEncoder};
use ra2_formats::archive::CfzArchive;
use std::io::Write;

fn block(payload: &[u8]) -> Vec<u8> {
    let mut zlib = ZlibEncoder::new(vec![], Compression::default());
    zlib.write_all(payload).unwrap();
    let mut stream = zlib.finish().unwrap();
    stream.truncate(stream.len() - 4);
    let mut out = ((stream.len() + 4) as u32).to_le_bytes().to_vec();
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(stream);
    out
}

#[test]
fn community_archive_with_stored_directory_decodes() {
    let readme = b"Components live in loose files.";
    let entry = block(readme);
    let mut directory = vec![];
    directory.extend((readme.len() as u32).to_le_bytes());
    directory.extend(12u32.to_le_bytes());
    directory.extend(1u32.to_le_bytes());
    directory.extend(10u16.to_le_bytes());
    directory.extend(b"readme.txt");
    let mut bytes = b"CFL3".to_vec();
    bytes.extend(((12 + entry.len()) as u32).to_le_bytes());
    bytes.extend((directory.len() as u32).to_le_bytes());
    bytes.extend(entry);
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((directory.len() as u32).to_le_bytes());
    bytes.extend(directory);
    let archive = CfzArchive::decode(&bytes).unwrap();
    assert_eq!(archive.get("README.TXT").unwrap(), readme);
}
