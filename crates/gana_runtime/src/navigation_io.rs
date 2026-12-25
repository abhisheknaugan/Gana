use super::NavMesh;
use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;

const MAX_BYTES: usize = 64 * 1024 * 1024;

impl NavMesh {
    pub fn encode(&self) -> Result<String, String> {
        let tagged = self.areas.iter().any(|&area| area != 0);
        let mut text = String::from(if tagged {
            "gana-nav 2\n"
        } else {
            "gana-nav 1\n"
        });
        for vertex in &self.vertices {
            writeln!(
                text,
                "v {:08x} {:08x} {:08x}",
                vertex[0].to_bits(),
                vertex[1].to_bits(),
                vertex[2].to_bits()
            )
            .map_err(|e| e.to_string())?;
            if text.len() > MAX_BYTES {
                return Err("Navigation file exceeds size limit".into());
            }
        }
        for polygon in &self.polygons {
            text.push('p');
            for index in polygon {
                write!(text, " {index}").map_err(|e| e.to_string())?;
            }
            text.push('\n');
            if text.len() > MAX_BYTES {
                return Err("Navigation file exceeds size limit".into());
            }
        }
        if tagged {
            for (polygon, &area) in self.areas.iter().enumerate() {
                if area != 0 {
                    writeln!(text, "a {polygon} {area}").map_err(|e| e.to_string())?;
                }
            }
        }
        text.push_str("end\n");
        if text.len() > MAX_BYTES {
            return Err("Navigation file exceeds size limit".into());
        }
        Ok(text)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Navigation file exceeds size limit".into());
        }
        let mut lines = text.lines();
        let tagged = match lines.next() {
            Some("gana-nav 1") => false,
            Some("gana-nav 2") => true,
            _ => return Err("Unsupported navigation format".into()),
        };
        let mut vertices = Vec::new();
        let mut polygons = Vec::new();
        let mut areas = std::collections::BTreeMap::new();
        let mut ended = false;
        for line in lines.by_ref() {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("v") if polygons.is_empty() && vertices.len() < 1_000_000 => {
                    let mut vertex = [0.; 3];
                    for component in &mut vertex {
                        let bits = words
                            .next()
                            .filter(|s| s.len() == 8)
                            .and_then(|s| u32::from_str_radix(s, 16).ok())
                            .ok_or("Invalid navigation vertex")?;
                        *component = f32::from_bits(bits);
                    }
                    if words.next().is_some() {
                        return Err("Invalid navigation vertex".into());
                    }
                    vertices.push(vertex);
                }
                Some("p") if polygons.len() < 100_000 && areas.is_empty() => {
                    let mut polygon = Vec::new();
                    for word in words {
                        if polygon.len() == 12 {
                            return Err("Invalid navigation polygon".into());
                        }
                        polygon.push(
                            word.parse::<u32>()
                                .map_err(|_| "Invalid navigation index")?,
                        );
                    }
                    polygons.push(polygon);
                }
                Some("a") if tagged && !polygons.is_empty() => {
                    let polygon = words
                        .next()
                        .and_then(|v| v.parse::<usize>().ok())
                        .ok_or("Invalid navigation area polygon")?;
                    let area = words
                        .next()
                        .and_then(|v| v.parse::<u8>().ok())
                        .ok_or("Invalid navigation area")?;
                    if polygon >= polygons.len()
                        || area == 0
                        || area >= 32
                        || words.next().is_some()
                        || areas.insert(polygon, area).is_some()
                    {
                        return Err("Invalid or duplicate navigation area".into());
                    }
                }
                Some("end") if words.next().is_none() => {
                    ended = true;
                    break;
                }
                _ => return Err("Invalid navigation record".into()),
            }
        }
        if !ended || lines.any(|line| !line.trim().is_empty()) {
            return Err("Incomplete navigation file".into());
        }
        let mut mesh = Self::new(vertices, polygons)?;
        for (polygon, area) in areas {
            mesh.set_polygon_area(polygon, area)?;
        }
        Ok(mesh)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        gana_core::scene_io::save_text(path, &self.encode()?)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("Navigation file exceeds size limit".into());
        }
        Self::decode(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn navigation_files_round_trip_and_reject_partial_data() {
        let field = gana_core::HeightField::flat(4, 4, 1., 0.).unwrap();
        let nav = NavMesh::from_heightfield(&field, Default::default(), &BTreeSet::new()).unwrap();
        let text = nav.encode().unwrap();
        let decoded = NavMesh::decode(&text).unwrap();
        assert_eq!(decoded.encode().unwrap(), text);
        assert!(NavMesh::decode(&text.replace("end\n", "")).is_err());
        assert!(NavMesh::decode(&(text.clone() + "p 0 1 2\n")).is_err());
        assert!(
            NavMesh::decode("gana-nav 1\nv 7fc00000 00000000 00000000\np 0 1 2\nend\n").is_err()
        );
    }

    #[test]
    fn navigation_area_records_round_trip_and_reject_invalid_tags() {
        let field = gana_core::HeightField::flat(4, 4, 1., 0.).unwrap();
        let mut mesh =
            NavMesh::from_heightfield(&field, Default::default(), &BTreeSet::new()).unwrap();
        mesh.set_polygon_area(2, 31).unwrap();
        let text = mesh.encode().unwrap();
        assert!(text.starts_with("gana-nav 2\n"));
        assert_eq!(NavMesh::decode(&text).unwrap().polygon_area(2), Some(31));
        assert!(NavMesh::decode(&text.replace("a 2 31", "a 2 32")).is_err());
        assert!(NavMesh::decode(&text.replace("a 2 31", "a 2 31\na 2 1")).is_err());
        assert!(NavMesh::decode(&text.replace("gana-nav 2", "gana-nav 1")).is_err());
    }
}
