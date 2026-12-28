use gana_core::{Texture, TextureUsage};
use gana_runtime::{
    AsyncVirtualTextureStreamer, TexturePage, VirtualPageUpload, VirtualTextureStreamer,
};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

fn read_async(
    stream: &mut AsyncVirtualTextureStreamer,
    expected: TexturePage,
) -> VirtualPageUpload {
    assert_eq!(stream.schedule(1).unwrap(), 1);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(upload) = stream.poll(1).pop() {
            assert_eq!(upload.page, expected);
            return upload;
        }
        assert!(stream.errors().is_empty());
        assert!(Instant::now() < deadline, "Timed out reading virtual page");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn compiled_pages_stream_with_fallback_and_recover_from_corruption() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "gana-virtual-workflow-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("source.png");
    let pixels: Vec<_> = (0..64 * 64)
        .flat_map(|i| [(i % 64) as u8, (i / 64) as u8, 70, 255])
        .collect();
    let image = Texture::new(64, 64, pixels).unwrap();
    std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
    let product = root.join("product");
    gana_assets::build_virtual_texture(&source, &product, 32, TextureUsage::Data).unwrap();
    let file = gana_assets::FileVirtualTexture::open(&product.join("pages.gvt")).unwrap();
    use gana_core::VirtualTextureSource;
    assert_eq!(
        file.read_page(1, 0, 0).unwrap(),
        image.fit_within(32, TextureUsage::Data).unwrap()
    );
    let mut stream = VirtualTextureStreamer::new(8).unwrap();
    assert!(stream.register(1, Arc::new(file)));
    stream.begin_frame();
    let root_page = TexturePage {
        texture: 1,
        mip: 1,
        x: 0,
        y: 0,
    };
    let fine = TexturePage {
        texture: 1,
        mip: 0,
        x: 1,
        y: 1,
    };
    assert_eq!(stream.update(1)[0].page, root_page);
    let path = product.join("m0-1-1.png");
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"corrupt").unwrap();
    assert!(stream.request(fine, 1.));
    assert!(stream.update(2).is_empty());
    assert!(stream.errors().contains_key(&fine));
    assert_eq!(stream.resolve(fine).unwrap().0, root_page);
    std::fs::write(path, good).unwrap();
    assert!(stream.retry(fine));
    let upload = stream.update(1).pop().unwrap();
    assert_eq!(upload.page, fine);
    assert_eq!(stream.resolve(fine).unwrap().0, fine);
    assert_eq!(stream.invalidate(fine), Some(upload.install.slot));
    assert_eq!(stream.resolve(fine).unwrap().0, root_page);
    assert_eq!(stream.update(1)[0].page, fine);
    assert_eq!(stream.unregister(1).len(), 2);

    let mut asynchronous = AsyncVirtualTextureStreamer::new(8, 2).unwrap();
    let file = gana_assets::FileVirtualTexture::open(&product.join("pages.gvt")).unwrap();
    assert!(asynchronous.register(1, Arc::new(file)));
    asynchronous.begin_frame();
    read_async(&mut asynchronous, root_page);
    assert!(asynchronous.request(fine, 1.));
    assert_eq!(
        &read_async(&mut asynchronous, fine).image.pixels()[..4],
        &[32, 32, 70, 255]
    );
    asynchronous.shutdown().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn edge_pages_are_padded_and_invalid_manifests_are_rejected() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-virtual-edge-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let image = Texture::new(35, 17, [10, 20, 30, 255].repeat(35 * 17)).unwrap();
    let source = root.join("source.png");
    std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
    let product = root.join("product");
    gana_assets::build_virtual_texture(&source, &product, 32, TextureUsage::Color).unwrap();
    let manifest = product.join("pages.gvt");
    let file = gana_assets::FileVirtualTexture::open(&manifest).unwrap();
    use gana_core::VirtualTextureSource;
    let edge = file.read_page(0, 1, 0).unwrap();
    assert_eq!(edge.pixels(), [10, 20, 30, 255].repeat(32 * 32));
    assert!(file.read_page(0, 2, 0).is_err());
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, format!("{text}0 0 0 0000000000000000\n")).unwrap();
    assert!(gana_assets::FileVirtualTexture::open(&manifest).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "disk-backed virtual page streaming benchmark"]
fn async_virtual_page_read_benchmark() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("gana-virtual-bench-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("source.png");
    let pixels: Vec<_> = (0..512 * 512)
        .flat_map(|i| [(i % 512) as u8, (i / 512) as u8, 70, 255])
        .collect();
    let image = Texture::new(512, 512, pixels).unwrap();
    std::fs::write(&source, gana_assets::encode_png_texture(&image)).unwrap();
    let product = root.join("product");
    gana_assets::build_virtual_texture(&source, &product, 32, TextureUsage::Data).unwrap();
    let file = Arc::new(gana_assets::FileVirtualTexture::open(&product.join("pages.gvt")).unwrap());
    let mut sync = VirtualTextureStreamer::new(512).unwrap();
    let mut asynchronous = AsyncVirtualTextureStreamer::new(512, 64).unwrap();
    assert!(sync.register(1, file.clone()));
    assert!(asynchronous.register(1, file));
    sync.begin_frame();
    asynchronous.begin_frame();
    for y in 0..16 {
        for x in 0..16 {
            let page = TexturePage {
                texture: 1,
                mip: 0,
                x,
                y,
            };
            assert!(sync.request(page, 1.));
            assert!(asynchronous.request(page, 1.));
        }
    }
    let start = Instant::now();
    let expected = sync.update(512).len();
    let sync_time = start.elapsed();
    let start = Instant::now();
    let mut caller_time = Duration::ZERO;
    let mut count = 0;
    while count < expected {
        assert!(start.elapsed() < Duration::from_secs(30));
        let call = Instant::now();
        asynchronous.schedule(64).unwrap();
        let uploads = asynchronous.poll(64);
        count += uploads.len();
        caller_time += call.elapsed();
        assert!(asynchronous.errors().is_empty());
        if uploads.is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let wall_time = start.elapsed();
    assert_eq!(count, expected);
    asynchronous.shutdown().unwrap();
    eprintln!("{count} pages: sync caller {sync_time:?}, async caller {caller_time:?}, async wall {wall_time:?}");
    std::fs::remove_dir_all(root).unwrap();
}
