use gana_assets::{write_texture_mip_archive, ArchiveMipSource, TextureMipArchive};
use gana_core::{Texture, TextureUsage};
use gana_runtime::{TextureMip, TextureMipStream};
use std::{
    fs::{self, File},
    sync::Arc,
};

#[test]
fn file_backed_mips_stream_and_preserve_fallback_on_corruption() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("mip-archive-test-{}.bin", std::process::id()));
    let image = Texture::new(8, 4, [23, 80, 140, 255].repeat(32)).unwrap();
    let mut bytes = Vec::new();
    write_texture_mip_archive(&mut bytes, &image, TextureUsage::Color).unwrap();
    // Damage only level zero. The coarsest fallback remains readable.
    let payload_start = 32 + 32 * (image.width().ilog2() as usize + 1);
    bytes[payload_start] ^= 1;
    fs::write(&path, bytes).unwrap();
    let archive = TextureMipArchive::open(File::open(&path).unwrap()).unwrap();
    let provider = Arc::new(ArchiveMipSource::new(archive));
    let mut stream = TextureMipStream::new(1024);
    let root = stream
        .register_source(1, provider.clone(), TextureUsage::Color)
        .unwrap();
    let fine = TextureMip {
        texture: 1,
        level: 0,
    };
    stream.begin_frame();
    assert!(stream.request(fine, 1.));
    assert!(stream.update(1).is_empty());
    assert!(stream.take_errors().contains_key(&fine));
    assert_eq!(stream.resolve(fine).unwrap().0, root.key);
    assert!(stream
        .replace_source(1, provider.clone(), TextureUsage::Normal)
        .is_err());
    assert_eq!(stream.resolve(fine).unwrap().0, root.key);
    drop(stream);
    drop(provider);
    fs::remove_file(path).unwrap();
}
