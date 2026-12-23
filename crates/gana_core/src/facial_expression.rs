use std::{collections::BTreeMap, fmt::Write};

/// Portable named morph weights for a facial expression.
#[derive(Clone, Debug, Default)]
pub struct FacialExpression {
    weights: BTreeMap<String, f32>,
}

impl FacialExpression {
    pub const MAX_BYTES: usize = 1024 * 1024;
    const HEADER: &'static str = "gana-facial-expression 1";

    pub fn new(entries: impl IntoIterator<Item = (String, f32)>) -> Result<Self, String> {
        let mut weights = BTreeMap::new();
        for (name, weight) in entries {
            if name.is_empty()
                || name.len() > 256
                || name.chars().any(char::is_control)
                || !weight.is_finite()
                || weights.len() >= 128
                || weights.insert(name, weight).is_some()
            {
                return Err("Invalid or duplicate facial expression weight".into());
            }
        }
        Ok(Self { weights })
    }

    pub fn weights(&self) -> &BTreeMap<String, f32> {
        &self.weights
    }

    pub fn encode(&self) -> String {
        let mut text = format!("{}\n", Self::HEADER);
        for (name, weight) in &self.weights {
            writeln!(&mut text, "{name}\t{weight}").unwrap();
        }
        text
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        if text.len() > Self::MAX_BYTES {
            return Err("Facial expression is too large".into());
        }
        let mut lines = text.lines();
        if lines.next() != Some(Self::HEADER) {
            return Err("Unsupported facial expression".into());
        }
        let entries = lines
            .take(129)
            .map(|line| {
                let (name, weight) = line.split_once('\t').ok_or("Expected a name and weight")?;
                let weight = weight.parse::<f32>().map_err(|_| "Invalid facial weight")?;
                Ok((name.to_owned(), weight))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::new(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn facial_expression_round_trips_and_rejects_invalid_weights() {
        let expression =
            FacialExpression::new([("smile left".into(), 0.75), ("blink".into(), -0.2)]).unwrap();
        assert_eq!(
            FacialExpression::decode(&expression.encode())
                .unwrap()
                .weights(),
            expression.weights()
        );
        assert!(FacialExpression::decode("gana-facial-expression 1\nsmile\tNaN\n").is_err());
        assert!(FacialExpression::decode("gana-facial-expression 1\nx\t0\nx\t1\n").is_err());
        assert!(FacialExpression::decode("gana-facial-expression 2\n").is_err());
    }
}
