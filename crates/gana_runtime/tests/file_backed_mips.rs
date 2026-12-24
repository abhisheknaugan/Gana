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

#[test]
fn material_sources_use_cached_archives_by_usage() {
    use gana_assets::{open_cached_texture_mips, CacheState};
    use gana_core::{Material, Mesh, NormalTexture, TextureMipSource};
    use gana_runtime::{resolve_render_surface, SurfaceMipStream};
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target")
        .join(format!("surface-mip-cache-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let image = Texture::new(4, 4, [128, 128, 255, 255].repeat(16)).unwrap();
    let mesh = Mesh::new(vec![[0.; 3], [1., 0., 0.], [0., 1., 0.]], vec![[0, 1, 2]])
        .unwrap()
        .with_materials(vec![Material::default()], vec![0])
        .unwrap()
        .with_textures(vec![[0.; 2]; 3], vec![image], vec![Some(0)])
        .unwrap()
        .with_normal_textures(vec![Some(NormalTexture {
            texture: 0,
            scale: 1.,
        })])
        .unwrap();
    let surface = resolve_render_surface(&mesh, Some(0), None);
    let mut stream = SurfaceMipStream::new(1024);
    let uploads = stream
        .register_with_sources(&mesh, surface, |key, image| {
            let (source, state) = open_cached_texture_mips(image, key.usage, &dir)?;
            assert_eq!(state, CacheState::Built);
            Ok(Arc::new(source) as Arc<dyn TextureMipSource>)
        })
        .unwrap();
    assert_eq!(uploads.len(), 2);
    stream.begin_frame();
    stream.request(&mesh, surface, [4., 4.], 1.).unwrap();
    assert_eq!(stream.update(2).len(), 2);
    assert!(stream.take_errors().is_empty());
    drop(stream);
    fs::remove_dir_all(dir).unwrap();
}
