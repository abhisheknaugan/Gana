use super::*;

#[test]
fn gltf_texture_transform_bakes_selected_uv_set() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/textured-quad.gltf");
    let original = import_gltf(&path).unwrap();
    let source = std::fs::read_to_string(path).unwrap()
        .replace("TEXCOORD_0", "TEXCOORD_1")
        .replace("\"asset\":", "\"extensionsRequired\":[\"KHR_texture_transform\"],\"asset\":")
        .replace("\"baseColorTexture\": {", r#""baseColorTexture": {"texCoord":0,"extensions":{"KHR_texture_transform":{"texCoord":1,"offset":[0.25,0.5],"scale":[2,3],"rotation":1.5707963267948966}},"#);
    let doc = parse_json(source.as_bytes()).unwrap();
    let files = SourceFiles::Live(Path::new("."));
    let buffers = load_buffers(&doc, None, files).unwrap();
    let transformed = convert(&doc, &buffers, "Transformed".into(), files).unwrap();
    for (source, actual) in original
        .mesh
        .texcoords()
        .iter()
        .zip(transformed.mesh.texcoords())
    {
        let expected = [0.25 - 3. * source[1], 0.5 + 2. * source[0]];
        assert!((actual[0] - expected[0]).abs() < 1e-5);
        assert!((actual[1] - expected[1]).abs() < 1e-5);
    }
}

#[test]
fn gltf_texture_transform_rejects_conflicting_or_invalid_mappings() {
    let material = json::parse(r#"{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}},"normalTexture":{"index":1,"extensions":{"KHR_texture_transform":{"scale":[2,2]}}}}"#).unwrap();
    assert!(material_texture_coordinates(&material).is_err());
    let info =
        json::parse(r#"{"extensions":{"KHR_texture_transform":{"rotation":"bad"}}}"#).unwrap();
    assert!(texture_coordinates(&info).is_err());
    let info = json::parse(r#"{"extensions":{"UNKNOWN":{}}}"#).unwrap();
    assert!(texture_coordinates(&info).is_err());
}

#[test]
#[ignore = "large external glTF buffer stress test"]
fn external_gltf_buffer_exceeds_legacy_aggregate_limit() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = std::env::temp_dir().join(format!("gana-large-buffer-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let offset = 128 * 1024 * 1024 + 4;
    let mut buffer = std::fs::File::create(dir.join("mesh.bin")).unwrap();
    buffer.seek(SeekFrom::Start(offset as u64)).unwrap();
    for value in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        buffer.write_all(&value.to_le_bytes()).unwrap();
    }
    drop(buffer);
    let document = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"buffers":[{{"uri":"mesh.bin","byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":{offset},"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}]}}"#,
        offset + 36
    );
    let path = dir.join("mesh.gltf");
    std::fs::write(&path, document).unwrap();
    let mesh = import_gltf(&path).unwrap();
    assert_eq!(mesh.mesh.triangles().len(), 1);
    let built = import_gltf_cached(&path, &dir.join("cache")).unwrap();
    let hit = import_gltf_cached(&path, &dir.join("cache")).unwrap();
    assert_eq!(built.state, CacheState::Built);
    assert_eq!(hit.state, CacheState::Hit);
    assert_eq!(mesh, hit.asset);
    let (snapshot, fingerprint) = import_model_snapshot(&path).unwrap();
    assert_eq!(snapshot, mesh);
    assert_eq!(model_fingerprint(&path).unwrap(), fingerprint);
    std::fs::remove_dir_all(dir).unwrap();
}

fn write_test_glb(path: &Path, offset: u32) {
    use std::io::{Seek, SeekFrom, Write};
    let size = offset + 36;
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"translation":[2,3,4]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"byteLength":SIZE}],"bufferViews":[{"buffer":0,"byteOffset":OFFSET,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}]}"#
        .replace("SIZE", &size.to_string()).replace("OFFSET", &offset.to_string());
    let mut json = json.into_bytes();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(b"glTF").unwrap();
    file.write_all(&2u32.to_le_bytes()).unwrap();
    file.write_all(&(12 + 8 + json.len() as u32 + 8 + size).to_le_bytes())
        .unwrap();
    file.write_all(&(json.len() as u32).to_le_bytes()).unwrap();
    file.write_all(&0x4e4f534au32.to_le_bytes()).unwrap();
    file.write_all(&json).unwrap();
    file.write_all(&size.to_le_bytes()).unwrap();
    file.write_all(&0x004e4942u32.to_le_bytes()).unwrap();
    file.seek(SeekFrom::Current(i64::from(offset))).unwrap();
    for value in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        file.write_all(&value.to_le_bytes()).unwrap();
    }
}

#[test]
fn glb_chunk_reader_validates_headers_and_skips_binary_for_inspection() {
    let path = std::env::temp_dir().join(format!("gana-glb-chunks-{}.glb", std::process::id()));
    write_test_glb(&path, 4);
    let (doc, bin) = read_glb_document(&path, false).unwrap();
    assert!(bin.is_none());
    let (loaded_doc, bin) = read_glb_document(&path, true).unwrap();
    assert_eq!(doc, loaded_doc);
    assert_eq!(bin.unwrap().len(), 40);
    assert_eq!(import_gltf(&path).unwrap().mesh.triangles(), &[[0, 1, 2]]);
    let mut bytes = std::fs::read(&path).unwrap();
    let original = bytes.clone();
    bytes.pop();
    std::fs::write(&path, bytes).unwrap();
    assert!(read_glb_document(&path, false).is_err());
    let mut duplicate = original.clone();
    duplicate.extend_from_slice(&0u32.to_le_bytes());
    duplicate.extend_from_slice(&0x004e4942u32.to_le_bytes());
    let length = duplicate.len() as u32;
    duplicate[8..12].copy_from_slice(&length.to_le_bytes());
    std::fs::write(&path, duplicate).unwrap();
    assert!(read_glb_document(&path, false).is_err());
    let mut invalid = original;
    invalid[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(&path, invalid).unwrap();
    assert!(read_glb_document(&path, false).is_err());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn sectioned_gltf_matches_static_import_with_node_transforms() {
    let path =
        std::env::temp_dir().join(format!("gana-section-transform-{}.glb", std::process::id()));
    write_test_glb(&path, 4);
    let single = import_gltf(&path).unwrap();
    let sections = import_gltf_sections(&path).unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].mesh.vertices()[0], [2., 3., 4.]);
    assert_eq!(sections[0].id, single.id);
    assert_eq!(sections[0].mesh, single.mesh);
    std::fs::remove_file(path).unwrap();
}

#[test]
#[ignore = "large geometry section import stress test"]
fn sectioned_gltf_imports_a_primitive_over_the_mesh_vertex_limit() {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("gana-section-large-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let count = MAX_VERTICES + 1;
    assert!(count.is_multiple_of(3));
    let mut bin = std::fs::File::create(dir.join("geometry.bin")).unwrap();
    for i in 0..count {
        let origin = (i / 3) as f32;
        let point = match i % 3 {
            0 => [origin, 0., 0.],
            1 => [origin + 0.5, 0., 0.],
            _ => [origin, 0.5, 0.],
        };
        for value in point {
            bin.write_all(&value.to_le_bytes()).unwrap();
        }
    }
    drop(bin);
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"translation":[2,3,4]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"uri":"geometry.bin","byteLength":SIZE}],"bufferViews":[{"buffer":0,"byteLength":SIZE}],"accessors":[{"bufferView":0,"componentType":5126,"count":COUNT,"type":"VEC3"}]}"#
        .replace("SIZE", &(count * 12).to_string()).replace("COUNT", &count.to_string());
    let path = dir.join("large.gltf");
    std::fs::write(&path, json).unwrap();
    let single = import_gltf(&path).unwrap();
    assert_eq!(single.mesh.vertices().len(), count);
    assert_eq!(single.mesh.triangles().len(), count / 3);
    let sections = import_gltf_sections(&path).unwrap();
    assert_eq!(sections.len(), 2);
    assert_eq!(
        sections
            .iter()
            .map(|s| s.mesh.triangles().len())
            .sum::<usize>(),
        count / 3
    );
    assert!(sections
        .iter()
        .all(|s| s.mesh.vertices().len() <= MAX_VERTICES));
    assert_eq!(sections[0].mesh.vertices()[0], [2., 3., 4.]);
    assert_eq!(sections[1].mesh.vertices().len(), 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "large GLB source import stress test"]
fn glb_larger_than_legacy_source_limit_imports_and_caches() {
    let dir = std::env::temp_dir().join(format!("gana-large-glb-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("triangle.glb");
    write_test_glb(&path, (MAX_FILE + 4) as u32);
    assert!(std::fs::metadata(&path).unwrap().len() > MAX_FILE as u64);
    let direct = import_gltf(&path).unwrap();
    let built = import_gltf_cached(&path, &dir.join("cache")).unwrap();
    let hit = import_gltf_cached(&path, &dir.join("cache")).unwrap();
    assert_eq!(built.state, CacheState::Built);
    assert_eq!(hit.state, CacheState::Hit);
    assert_eq!(direct, hit.asset);
    let (snapshot, fingerprint) = import_model_snapshot(&path).unwrap();
    assert_eq!(snapshot, direct);
    assert_eq!(model_fingerprint(&path).unwrap(), fingerprint);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "large external glTF buffer stress test"]
fn gltf_external_buffer_larger_than_legacy_limit_imports_and_caches() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = std::env::temp_dir().join(format!("gana-large-gltf-buffer-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let offset = MAX_FILE + 4;
    let length = offset + 36;
    let mut bin = std::fs::File::create(dir.join("geometry.bin")).unwrap();
    bin.seek(SeekFrom::Start(offset as u64)).unwrap();
    for value in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
        bin.write_all(&value.to_le_bytes()).unwrap();
    }
    drop(bin);
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"buffers":[{"uri":"geometry.bin","byteLength":SIZE}],"bufferViews":[{"buffer":0,"byteOffset":OFFSET,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}]}"#
        .replace("SIZE", &length.to_string()).replace("OFFSET", &offset.to_string());
    let path = dir.join("triangle.gltf");
    std::fs::write(&path, json).unwrap();
    let direct = import_gltf(&path).unwrap();
    let built = import_gltf_cached(&path, &dir.join("cache")).unwrap();
    let hit = import_gltf_cached(&path, &dir.join("cache")).unwrap();
    assert_eq!(built.state, CacheState::Built);
    assert_eq!(hit.state, CacheState::Hit);
    assert_eq!(direct, hit.asset);
    let (snapshot, fingerprint) = import_model_snapshot(&path).unwrap();
    assert_eq!(snapshot, direct);
    assert_eq!(model_fingerprint(&path).unwrap(), fingerprint);
    assert!(inspect_gltf_dependencies(&path).unwrap()[0]
        .fingerprint
        .is_ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn gltf_accessors_without_buffer_views_are_zero_initialized() {
    let doc = json::parse(
        r#"{"accessors":[
        {"componentType":5126,"count":3,"type":"VEC3"},
        {"componentType":5126,"count":3,"type":"VEC3","byteOffset":4}
    ]}"#,
    )
    .unwrap();
    let (access, _) = accessor(&doc, &[], 0, "VEC3", 3, &[5126]).unwrap();
    assert_eq!(access.stride, 12);
    assert_eq!(access.data.as_ref(), &[0; 36]);
    assert!(accessor(&doc, &[], 1, "VEC3", 3, &[5126]).is_err());
}

#[test]
fn gltf_sparse_accessors_apply_overrides_and_validate_indices() {
    let doc = json::parse(r#"{
        "bufferViews":[
            {"buffer":0,"byteOffset":0,"byteLength":12,"byteStride":4},
            {"buffer":0,"byteOffset":12,"byteLength":2},
            {"buffer":0,"byteOffset":16,"byteLength":8}
        ],
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"SCALAR",
             "sparse":{"count":2,"indices":{"bufferView":1,"componentType":5121},"values":{"bufferView":2}}},
            {"componentType":5126,"count":3,"type":"SCALAR",
             "sparse":{"count":2,"indices":{"bufferView":1,"componentType":5121},"values":{"bufferView":2}}}
        ]
    }"#).unwrap();
    let mut bytes = Vec::new();
    for value in [1f32, 2., 3.] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0, 2, 0, 0]);
    for value in [4f32, 6.] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for (index, expected) in [(0, [4f32, 2., 6.]), (1, [4f32, 0., 6.])] {
        let buffers = [bytes.clone()];
        let (access, _) = accessor(&doc, &buffers, index, "SCALAR", 1, &[5126]).unwrap();
        for (i, value) in expected.iter().enumerate() {
            assert_eq!(
                f32::from_bits(u32_at(&access.data, i * access.stride).unwrap()),
                *value
            );
        }
    }
    for indices in [[2, 1], [1, 1], [0, 3]] {
        let mut invalid = bytes.clone();
        invalid[12..14].copy_from_slice(&indices);
        assert!(accessor(&doc, &[invalid], 0, "SCALAR", 1, &[5126]).is_err());
    }
    bytes.truncate(20);
    assert!(accessor(&doc, &[bytes], 0, "SCALAR", 1, &[5126]).is_err());
}

#[test]
fn gltf_sparse_positions_import_as_mesh() {
    let doc = json::parse(r#"{
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "bufferViews":[{"buffer":0,"byteLength":2},{"buffer":0,"byteOffset":4,"byteLength":24}],
        "accessors":[{"componentType":5126,"count":3,"type":"VEC3",
            "sparse":{"count":2,"indices":{"bufferView":0,"componentType":5121},"values":{"bufferView":1}}}]
    }"#).unwrap();
    let mut bytes = vec![1, 2, 0, 0];
    for value in [1f32, 0., 0., 0., 1., 0.] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let asset = convert(
        &doc,
        &[bytes],
        "Sparse triangle".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(
        asset.mesh.vertices(),
        &[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]
    );
    assert_eq!(asset.mesh.triangles(), &[[0, 1, 2]]);
}

#[test]
fn gltf_mirrored_nodes_reverse_winding_after_composition() {
    let doc = json::parse(
        r#"{
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"mesh":0,"scale":[-1,1,1],"children":[1]},{"mesh":0,"scale":[-1,1,1]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1}}]}],
        "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
                     {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}]
    }"#,
    )
    .unwrap();
    let mut bytes = Vec::new();
    for point in [
        [0f32, 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
        [0., 0., 1.],
        [0., 0., 1.],
        [0., 0., 1.],
    ] {
        for value in point {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    let asset = convert(
        &doc,
        &[bytes],
        "Mirrored".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(asset.mesh.triangles(), &[[0, 2, 1], [3, 4, 5]]);
    assert!(asset
        .mesh
        .vertex_normals()
        .iter()
        .all(|n| *n == [0., 0., 1.]));
}

#[test]
fn gltf_triangle_strips_and_fans_preserve_winding() {
    let mut bytes = Vec::new();
    for point in [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]] {
        for value in point {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 1, 2, 2, 3]);
    let source = |mode: usize, indexed: bool| {
        let index = if indexed { r#", "indices":1"# } else { "" };
        json::parse(&format!(r#"{{
            "asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"mode":{mode},"attributes":{{"POSITION":0}}{index}}}]}}],
            "bufferViews":[{{"buffer":0,"byteLength":48}},{{"buffer":0,"byteOffset":48,"byteLength":5}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"}},
            {{"bufferView":1,"componentType":5121,"count":5,"type":"SCALAR"}}]
        }}"#)).unwrap()
    };
    let import = |mode, indexed| {
        convert(
            &source(mode, indexed),
            &[bytes.clone()],
            "Primitive".into(),
            SourceFiles::Live(Path::new(".")),
        )
    };
    assert_eq!(
        import(5, false).unwrap().mesh.triangles(),
        &[[0, 1, 2], [2, 1, 3]]
    );
    assert_eq!(
        import(6, false).unwrap().mesh.triangles(),
        &[[0, 1, 2], [0, 2, 3]]
    );
    assert_eq!(import(5, true).unwrap().mesh.triangles(), &[[0, 1, 2]]);
    assert!(import(4, false).is_err());
    assert!(import(1, false).is_err());
}

#[test]
fn gltf_material_alpha_respects_alpha_mode() {
    let primitive = json::parse(r#"{"material":0}"#).unwrap();
    let material_for = |mode: &str, alpha: f32| {
        let doc = json::parse(&format!(
            r#"{{"materials":[{{{mode}"pbrMetallicRoughness":{{"baseColorFactor":[0.2,0.3,0.4,{alpha}]}}}}]}}"#
        )).unwrap();
        material(&doc, &primitive)
    };
    assert_eq!(material_for("", 0.2).unwrap().base_color[3], 1.);
    assert_eq!(
        material_for(r#""alphaMode":"OPAQUE","#, 0.2)
            .unwrap()
            .base_color[3],
        1.
    );
    assert_eq!(
        material_for(r#""alphaMode":"MASK","#, 0.2)
            .unwrap()
            .base_color[3],
        1.
    );
    assert_eq!(
        material_for(r#""alphaMode":"BLEND","#, 0.2)
            .unwrap()
            .base_color[3],
        0.2
    );
    assert!(material_for(r#""alphaMode":"UNKNOWN","#, 0.2).is_err());
    assert!(material_for("", 2.).is_err());
}

#[test]
fn gltf_jpeg_sources_and_mime_validation() {
    let jpeg = include_bytes!("../../../examples/assets/texture-test.jpg");
    let mut doc =
        json::parse(r#"{"textures":[{"source":0}],"images":[{"uri":"color.jpg"}]}"#).unwrap();
    let info = json::parse(r#"{"index":0}"#).unwrap();
    let mut files = std::collections::BTreeMap::new();
    files.insert("color.jpg".to_owned(), jpeg.to_vec());
    let mut geometry = Geometry::default();
    assert_eq!(
        texture_info(
            &doc,
            &info,
            &[],
            SourceFiles::Snapshot(&files),
            &mut geometry
        )
        .unwrap(),
        Some(0)
    );
    assert_eq!(geometry.textures[0].width(), 2);

    doc["images"][0] = json::parse(r#"{"bufferView":0,"mimeType":"image/jpeg"}"#).unwrap();
    doc["bufferViews"] =
        json::parse(&format!(r#"[{{"buffer":0,"byteLength":{}}}]"#, jpeg.len())).unwrap();
    let mut geometry = Geometry::default();
    assert_eq!(
        texture_info(
            &doc,
            &info,
            &[jpeg.to_vec()],
            SourceFiles::Snapshot(&files),
            &mut geometry
        )
        .unwrap(),
        Some(0)
    );
    doc["images"][0]["mimeType"] = "image/png".into();
    assert!(texture_info(
        &doc,
        &info,
        &[jpeg.to_vec()],
        SourceFiles::Snapshot(&files),
        &mut Geometry::default()
    )
    .is_err());
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in jpeg.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        encoded.push(DIGITS[((n >> 18) & 63) as usize] as char);
        encoded.push(DIGITS[((n >> 12) & 63) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            DIGITS[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            DIGITS[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    doc["images"][0] = json::parse("{}").unwrap();
    doc["images"][0]["uri"] = format!("data:image/jpeg;base64,{encoded}").into();
    assert_eq!(
        texture_info(
            &doc,
            &info,
            &[],
            SourceFiles::Snapshot(&files),
            &mut Geometry::default()
        )
        .unwrap(),
        Some(0)
    );
    doc["images"][0] = json::parse(r#"{"uri":"data:image/jpeg;base64,AAAA"}"#).unwrap();
    assert!(texture_info(
        &doc,
        &info,
        &[],
        SourceFiles::Snapshot(&files),
        &mut Geometry::default()
    )
    .is_err());
}

#[test]
fn surface_maps_survive_import_cache_scene_and_validate_strength() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/normal-quad.gltf");
    let mut doc = parse_json(&std::fs::read(path).unwrap()).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    doc["materials"][0]["emissiveTexture"] = json::parse(r#"{"index":0}"#).unwrap();
    doc["materials"][0]["occlusionTexture"] = json::parse(r#"{"index":0,"strength":0.4}"#).unwrap();
    let asset = convert(
        &doc,
        &buffers,
        "Surface".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    let maps = asset.mesh.surface_textures()[0];
    assert!(maps.emissive.is_some());
    assert_eq!(maps.occlusion.unwrap().strength, 0.4);
    let key = "c".repeat(64);
    let product = cache_product::encode(&asset, &key).unwrap();
    assert_eq!(
        cache_product::decode(&product, &key, "Surface").unwrap(),
        asset
    );
    let mut scene = Scene::default();
    scene.add_asset(asset.clone()).unwrap();
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );
    assert!((*asset.mesh)
        .clone()
        .with_surface_textures(vec![SurfaceTextures {
            emissive: Some(u32::MAX),
            occlusion: None,
        }])
        .is_err());
    doc["materials"][0]["occlusionTexture"]["strength"] = 2.into();
    assert!(convert(
        &doc,
        &buffers,
        "Invalid".into(),
        SourceFiles::Live(Path::new("."))
    )
    .is_err());
}

#[test]
fn emissive_factor_survives_import_cache_and_scene() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/normal-quad.gltf");
    let bytes = std::fs::read(path).unwrap();
    let mut doc = parse_json(&bytes).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    let original = convert(
        &doc,
        &buffers,
        "Quad".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    doc["materials"][0]["emissiveFactor"] = json::parse("[0.25,0.5,1.0]").unwrap();
    let asset = convert(
        &doc,
        &buffers,
        "Quad".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(asset.mesh.materials()[0].emissive, [0.25, 0.5, 1.]);
    assert_ne!(asset.id, original.id);
    let key = "b".repeat(64);
    let product = cache_product::encode(&asset, &key).unwrap();
    assert_eq!(
        cache_product::decode(&product, &key, "Quad").unwrap(),
        asset
    );
    let mut scene = gana_core::Scene::default();
    scene.add_asset(asset).unwrap();
    let encoded = gana_core::scene_io::encode(&scene).unwrap();
    assert_eq!(gana_core::scene_io::decode(&encoded).unwrap(), scene);
    doc["materials"][0]["emissiveFactor"] = json::parse("[0,2,0]").unwrap();
    assert!(convert(
        &doc,
        &buffers,
        "Invalid".into(),
        SourceFiles::Live(Path::new("."))
    )
    .is_err());
}
use gana_core::{scene_io, Material, Scene, SceneObject, Transform};

#[test]
fn metallic_roughness_maps_round_trip_and_validate() {
    let source = include_str!("../../../examples/assets/metallic-roughness-quad.gltf");
    let mut doc = parse_json(source.as_bytes()).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    let mut original_doc = doc.clone();
    original_doc["materials"][0]["pbrMetallicRoughness"]["metallicRoughnessTexture"] =
        JsonValue::Null;
    let original = convert(
        &original_doc,
        &buffers,
        "Original".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    let asset = convert(
        &doc,
        &buffers,
        "Packed".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(asset.mesh.metallic_roughness_textures(), &[Some(1)]);
    assert_eq!(asset.mesh.normal_textures()[0].unwrap().texture, 2);
    assert_ne!(asset.id, original.id);
    assert!((*asset.mesh)
        .clone()
        .with_metallic_roughness_textures(vec![Some(99)])
        .is_err());
    let key = "a".repeat(64);
    let bytes = cache_product::encode(&asset, &key).unwrap();
    assert_eq!(
        cache_product::decode(&bytes, &key, "Packed").unwrap(),
        asset
    );
    let mut scene = Scene::default();
    scene.add_asset(asset).unwrap();
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );
    doc["materials"][0]["pbrMetallicRoughness"]["metallicRoughnessTexture"]["texCoord"] = 1.into();
    assert!(convert(
        &doc,
        &buffers,
        "Invalid".into(),
        SourceFiles::Live(Path::new("."))
    )
    .is_err());
}

#[test]
fn version_ten_textured_scenes_still_load() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/normal-quad.gltf");
    let mut scene = Scene::default();
    scene.add_asset(import_gltf(&path).unwrap()).unwrap();
    let encoded = scene_io::encode(&scene).unwrap();
    let mut legacy = String::from("gana-scene 10\n");
    for line in encoded.lines().skip(1).filter(|line| {
        !line.starts_with("environment-light ") && !line.starts_with("post-processing ")
    }) {
        legacy.push_str(if line.starts_with("m ") {
            line.strip_suffix(" -1").unwrap()
        } else if line.starts_with("lighting ") {
            line.rsplit_once(' ').unwrap().0
        } else {
            line
        });
        legacy.push('\n');
    }
    assert_eq!(scene_io::decode(&legacy).unwrap(), scene);
}

#[test]
fn imports_smooth_normals_and_transforms_them_under_nonuniform_scale() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/smooth-sphere.gltf");
    let source = std::fs::read_to_string(path).unwrap();
    let mut doc = parse_json(source.as_bytes()).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    let original = convert(
        &doc,
        &buffers,
        "Sphere".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(
        original.mesh.vertex_normals().len(),
        original.mesh.vertices().len()
    );
    doc["nodes"][0]["scale"] = json::parse("[2,1,3]").unwrap();
    let scaled = convert(
        &doc,
        &buffers,
        "Scaled".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    let n = original.mesh.vertex_normals()[26];
    let expected = [n[0] / 2., n[1], n[2] / 3.];
    let length = expected.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!(scaled.mesh.vertex_normals()[26]
        .iter()
        .zip(expected)
        .all(|(a, b)| (a - b / length).abs() < 0.0001));
    let mut scene = Scene::default();
    scene.add_asset(scaled).unwrap();
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );
    doc["nodes"][0]["scale"] = json::parse("[0,1,1]").unwrap();
    assert!(convert(
        &doc,
        &buffers,
        "Singular".into(),
        SourceFiles::Live(Path::new("."))
    )
    .is_err());
}

#[test]
fn mixed_primitives_keep_missing_normals_as_face_fallbacks() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/smooth-sphere.gltf");
    let source = std::fs::read_to_string(path).unwrap();
    let mut doc = parse_json(source.as_bytes()).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    let mut flat = doc["meshes"][0]["primitives"][0].clone();
    flat["attributes"]["NORMAL"] = JsonValue::Null;
    let smooth = doc["meshes"][0]["primitives"][0].clone();
    doc["meshes"][0]["primitives"] = json::JsonValue::new_array();
    doc["meshes"][0]["primitives"].push(flat).unwrap();
    doc["meshes"][0]["primitives"].push(smooth).unwrap();
    let asset = convert(
        &doc,
        &buffers,
        "Mixed".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    let half = asset.mesh.vertices().len() / 2;
    assert!(asset.mesh.vertex_normals()[..half]
        .iter()
        .all(|n| *n == [0.; 3]));
    assert!(asset.mesh.vertex_normals()[half..]
        .iter()
        .all(|n| *n != [0.; 3]));
    assert_eq!(
        asset.mesh.face_normals().len(),
        asset.mesh.triangles().len()
    );
}

#[test]
fn normal_maps_round_trip_and_validate_scale() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/normal-quad.gltf");
    let asset = import_gltf(&path).unwrap();
    let normal = asset.mesh.normal_textures()[0].unwrap();
    assert_eq!(normal.texture, 1);
    assert_eq!(normal.scale, 1.0);
    assert_eq!(asset.mesh.face_normals(), &[[0., 1., 0.]; 2]);
    let smooth = (*asset.mesh)
        .clone()
        .with_vertex_normals(vec![[0., 1., 0.]; 4])
        .unwrap();
    assert!(smooth.face_normals().is_empty());
    let asset = MeshAsset::new("Smooth normal map".into(), smooth).unwrap();
    let mut scene = Scene::default();
    scene.add_asset(asset).unwrap();
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );
    let source = std::fs::read_to_string(path)
        .unwrap()
        .replace("\"scale\": 1.0", "\"scale\": -17.0");
    let doc = parse_json(source.as_bytes()).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    assert!(convert(
        &doc,
        &buffers,
        "Invalid normal".into(),
        SourceFiles::Live(Path::new("."))
    )
    .is_err());
}

#[test]
fn reads_version_five_texture_scenes() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/textured-quad.gltf");
    let mut scene = Scene::default();
    scene.add_asset(import_gltf(&path).unwrap()).unwrap();
    let encoded = scene_io::encode(&scene).unwrap();
    let mut legacy = String::from("gana-scene 5\n");
    for line in encoded.lines().skip(1).filter(|line| {
        !line.starts_with("environment-light ") && !line.starts_with("post-processing ")
    }) {
        if line.starts_with("lighting ") {
            continue;
        }
        if line.starts_with("m ") {
            legacy.push_str(line.rsplitn(4, ' ').last().unwrap());
        } else if line.starts_with("mesh ") {
            legacy.push_str(line.strip_suffix(" 0").unwrap());
        } else {
            legacy.push_str(line);
        }
        legacy.push('\n');
    }
    assert_eq!(scene_io::decode(&legacy).unwrap(), scene);
}

#[test]
fn textured_mesh_round_trips_and_requires_uvs() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/textured-quad.gltf");
    let asset = import_gltf(&path).unwrap();
    assert_eq!(asset.mesh.texcoords().len(), 4);
    assert_eq!(asset.mesh.textures().len(), 1);
    assert_eq!(asset.mesh.textures()[0].width(), 8);
    assert_eq!(asset.mesh.material_textures(), &[Some(0)]);
    let mut scene = Scene::default();
    scene.add_asset(asset).unwrap();
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );

    let source = std::fs::read_to_string(path)
        .unwrap()
        .replace("TEXCOORD_0", "TEXCOORD_1");
    let doc = parse_json(source.as_bytes()).unwrap();
    let buffers = load_buffers(&doc, None, SourceFiles::Live(Path::new("."))).unwrap();
    assert!(convert(
        &doc,
        &buffers,
        "Missing UV".into(),
        SourceFiles::Live(Path::new("."))
    )
    .is_err());
}

#[test]
fn reads_version_four_material_scenes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
    let mut scene = Scene::default();
    scene.add_asset(import_gltf(&path).unwrap()).unwrap();
    let encoded = scene_io::encode(&scene).unwrap();
    let mut lines = encoded.lines();
    assert_eq!(lines.next(), Some("gana-scene 53"));
    let mut legacy = String::from("gana-scene 4\n");
    for line in lines {
        if line.starts_with("lighting ")
            || line.starts_with("environment-light ")
            || line.starts_with("post-processing ")
        {
            continue;
        }
        if line.starts_with("mesh ") {
            legacy.push_str(line.strip_suffix(" 0").unwrap().strip_suffix(" 0").unwrap());
        } else {
            legacy.push_str(line);
        }
        legacy.push('\n');
    }
    assert_eq!(scene_io::decode(&legacy).unwrap(), scene);
}

#[test]
fn imports_example_and_round_trips_scene() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/pyramid.gltf");
    let asset = import_gltf(&path).unwrap();
    assert_eq!(asset.mesh.vertices().len(), 5);
    assert_eq!(asset.mesh.triangles().len(), 6);
    assert_eq!(asset.mesh.materials().len(), 1);
    assert_eq!(asset.mesh.materials()[0].base_color, [0.72, 0.24, 0.08, 1.]);
    assert_eq!(asset.mesh.materials()[0].roughness, 0.3);
    assert_eq!(asset.mesh.materials()[0].metallic, 0.65);
    assert_eq!(asset.mesh.triangle_materials(), &[0; 6]);
    assert!(asset.mesh.ray_hit([0., 3., 0.], [0., -1., 0.]).is_some());
    assert!(asset.mesh.ray_hit([5., 3., 0.], [0., -1., 0.]).is_none());
    let mut scene = Scene::default();
    let id = scene.add_asset(asset).unwrap();
    scene.objects.push(SceneObject {
        id: 1,
        parent: None,
        mesh: Some(id),
        material: Some(Material::default()),
        name: "Pyramid".into(),
        transform: Transform::default(),
    });
    assert_eq!(
        scene_io::decode(&scene_io::encode(&scene).unwrap()).unwrap(),
        scene
    );
}

#[test]
fn imports_glb_with_node_transforms_and_strided_positions() {
    let mut bin = Vec::new();
    for v in [[0_f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
        for x in v {
            bin.extend(x.to_le_bytes());
        }
        bin.extend(0_u32.to_le_bytes());
    }
    for i in [0_u16, 1, 2] {
        bin.extend(i.to_le_bytes());
    }
    let json = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"translation":[2,0,0],"children":[1]},{"mesh":0,"scale":[2,2,2]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"buffers":[{"byteLength":54}],"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":48,"byteStride":16},{"buffer":0,"byteOffset":48,"byteLength":6}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}]}"#;
    let mut json = json.as_bytes().to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut glb = Vec::new();
    glb.extend(b"glTF");
    glb.extend(2_u32.to_le_bytes());
    glb.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    glb.extend((json.len() as u32).to_le_bytes());
    glb.extend(0x4e4f534a_u32.to_le_bytes());
    glb.extend(json);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004e4942_u32.to_le_bytes());
    glb.extend(bin);
    let (json, bin) = unpack_glb(&glb).unwrap();
    let doc = parse_json(json).unwrap();
    let buffers = load_buffers(&doc, bin, SourceFiles::Live(Path::new("."))).unwrap();
    let asset = convert(
        &doc,
        &buffers,
        "Triangle".into(),
        SourceFiles::Live(Path::new(".")),
    )
    .unwrap();
    assert_eq!(
        asset.mesh.vertices(),
        &[[2., 0., 0.], [4., 0., 0.], [2., 2., 0.]]
    );
    assert_eq!(asset.mesh.triangles(), &[[0, 1, 2]]);
    assert!(unpack_glb(&glb[..glb.len() - 1]).is_err());
}

#[test]
fn rejects_bad_inputs() {
    assert!(base64("abc").is_err());
    assert_eq!(base64("AQIDBA==").unwrap(), vec![1, 2, 3, 4]);
    assert!(external_buffer_limited(Path::new("."), "../secret.bin", usize::MAX).is_err());
    assert!(parse_json(&[b'['; 65]).is_err());
    let doc = parse_json(
        br#"{"asset":{"version":"2.0"},"extensionsRequired":["KHR_draco_mesh_compression"]}"#,
    )
    .unwrap();
    assert!(convert(&doc, &[], "Test".into(), SourceFiles::Live(Path::new("."))).is_err());
}
