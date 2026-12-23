//! Portable, named local rotation offsets for character poses.
use crate::Rotation;
use std::collections::BTreeMap;
use std::fmt::Write;

const HEADER: &str = "gana-joint-offsets 1";
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_JOINTS: usize = 4096;

#[derive(Clone, Debug, Default)]
pub struct JointRotationOffsets {
    joints: BTreeMap<String, Rotation>,
}

impl JointRotationOffsets {
    pub const MAX_BYTES: usize = MAX_BYTES;
    pub fn new(entries: impl IntoIterator<Item = (String, Rotation)>) -> Result<Self, String> {
        let mut joints = BTreeMap::new();
        for (name, rotation) in entries {
            if name.is_empty()
                || name.len() > 256
                || joints.len() >= MAX_JOINTS
                || joints.insert(name, rotation).is_some()
            {
                return Err("Invalid or duplicate joint offset".into());
            }
        }
        Ok(Self { joints })
    }

    pub fn joints(&self) -> &BTreeMap<String, Rotation> {
        &self.joints
    }

    pub fn encode(&self) -> Result<String, String> {
        let mut out = format!("{HEADER}\n");
        for (name, rotation) in &self.joints {
            out.push_str("joint ");
            for byte in name.bytes() {
                write!(&mut out, "{byte:02x}").map_err(|e| e.to_string())?;
            }
            let [x, y, z, w] = rotation.xyzw();
            writeln!(&mut out, " {x} {y} {z} {w}").map_err(|e| e.to_string())?;
        }
        if out.len() > MAX_BYTES {
            return Err("Joint offset document too large".into());
        }
        Ok(out)
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > MAX_BYTES {
            return Err("Joint offset document too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return Err("Unsupported joint offset document".into());
        }
        let mut entries = Vec::new();
        for line in lines.filter(|l| !l.trim().is_empty()) {
            if entries.len() >= MAX_JOINTS {
                return Err("Too many joint offsets".into());
            }
            let p: Vec<_> = line.split_whitespace().collect();
            if p.len() != 6
                || p[0] != "joint"
                || p[1].len() > 512
                || p[1].len() % 2 != 0
                || !p[1].bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err("Invalid joint offset record".into());
            }
            let bytes = (0..p[1].len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&p[1][i..i + 2], 16).map_err(|e| e.to_string()))
                .collect::<Result<Vec<_>, _>>()?;
            let name = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            let mut q = [0.; 4];
            for i in 0..4 {
                q[i] = p[i + 2].parse().map_err(|_| "Invalid joint rotation")?;
            }
            entries.push((name, Rotation::from_xyzw(q)?));
        }
        Self::new(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_named_offsets_and_reject_invalid_records() {
        let rotation = Rotation::from_xyzw([0., 0.2, 0., 1.]).unwrap();
        let doc = JointRotationOffsets::new([
            ("left arm".into(), rotation),
            ("肩".into(), Rotation::default()),
        ])
        .unwrap();
        let decoded = JointRotationOffsets::decode(&doc.encode().unwrap()).unwrap();
        assert_eq!(decoded.joints().len(), 2);
        assert!((decoded.joints()["left arm"].xyzw()[1] - rotation.xyzw()[1]).abs() < 1e-6);
        assert!(
            JointRotationOffsets::decode("gana-joint-offsets 1\njoint 61 NaN 0 0 1\n").is_err()
        );
        assert!(JointRotationOffsets::decode(
            "gana-joint-offsets 1\njoint 61 0 0 0 1\njoint 61 0 0 0 1\n"
        )
        .is_err());
        assert!(JointRotationOffsets::decode("gana-joint-offsets 2\n").is_err());
    }
}
