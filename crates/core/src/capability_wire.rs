//! Versioned binary representation for decoded portable contract values.
//! No execution, authentication, contract negotiation or transport I/O.
use crate::{CapabilityContract, CapabilityValueError, ContractValue};
use std::collections::BTreeMap;
use thiserror::Error;

const MAGIC: &[u8; 4] = b"CV01";
pub const MAX_CAPABILITY_FRAME_BYTES: usize = 2 * 1024 * 1024;
const MAX_NODES: usize = 16_384;
const MAX_PAYLOAD: usize = 1024 * 1024;
const MAX_DEPTH: usize = 8;
const MAX_FIELDS: usize = 32;
const MAX_KEY_BYTES: usize = 48;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CapabilityWireError {
    #[error("portable value rejected: {0}")]
    Value(#[from] CapabilityValueError),
    #[error("unsupported portable frame header")]
    Version,
    #[error("malformed portable frame")]
    Malformed,
    #[error("portable frame exceeds decoding budget")]
    Limit,
    #[error("noncanonical portable frame")]
    Noncanonical,
}

fn length(out: &mut Vec<u8>, n: usize) {
    // All lengths passed to the encoder have already been bounded by
    // the portable value validator.
    out.extend_from_slice(&(n as u32).to_be_bytes());
}

fn bytes(out: &mut Vec<u8>, b: &[u8]) {
    length(out, b.len());
    out.extend_from_slice(b);
}

fn write_value(out: &mut Vec<u8>, value: &ContractValue) {
    use ContractValue as V;
    match value {
        V::Null => out.push(0),
        V::Boolean(false) => out.push(1),
        V::Boolean(true) => out.push(2),
        V::Integer(n) => {
            out.push(3);
            out.extend_from_slice(&n.to_be_bytes());
        }
        V::Float64(n) => {
            out.push(4);
            out.extend_from_slice(&n.to_bits().to_be_bytes());
        }
        V::Text(s) => {
            out.push(5);
            bytes(out, s.as_bytes());
        }
        V::Bytes(b) => {
            out.push(6);
            bytes(out, b);
        }
        V::List(items) => {
            out.push(7);
            length(out, items.len());
            for item in items {
                write_value(out, item);
            }
        }
        V::Record(fields) => {
            out.push(8);
            length(out, fields.len());
            for (key, value) in fields {
                bytes(out, key.as_bytes());
                write_value(out, value);
            }
        }
    }
}

struct Reader<'a> {
    remaining: &'a [u8],
    nodes: usize,
    payload: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], CapabilityWireError> {
        if n > self.remaining.len() {
            return Err(CapabilityWireError::Malformed);
        }
        let (head, tail) = self.remaining.split_at(n);
        self.remaining = tail;
        Ok(head)
    }

    fn count(&mut self) -> Result<usize, CapabilityWireError> {
        let raw: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| CapabilityWireError::Malformed)?;
        Ok(u32::from_be_bytes(raw) as usize)
    }

    fn account(&mut self, n: usize) -> Result<(), CapabilityWireError> {
        self.payload = self
            .payload
            .checked_add(n)
            .ok_or(CapabilityWireError::Limit)?;
        if self.payload > MAX_PAYLOAD {
            return Err(CapabilityWireError::Limit);
        }
        Ok(())
    }

    fn blob(&mut self, max: usize) -> Result<&'a [u8], CapabilityWireError> {
        let n = self.count()?;
        if n > max {
            return Err(CapabilityWireError::Limit);
        }
        self.account(n)?;
        self.take(n)
    }

    fn value(&mut self, depth: usize) -> Result<ContractValue, CapabilityWireError> {
        use CapabilityWireError as E;
        use ContractValue as V;
        if depth > MAX_DEPTH || self.nodes >= MAX_NODES {
            return Err(E::Limit);
        }
        self.nodes += 1;
        let tag = self.take(1)?[0];
        match tag {
            0 => Ok(V::Null),
            1 | 2 => {
                self.account(1)?;
                Ok(V::Boolean(tag == 2))
            }
            3 => {
                self.account(8)?;
                let raw: [u8; 8] = self.take(8)?.try_into().map_err(|_| E::Malformed)?;
                Ok(V::Integer(i64::from_be_bytes(raw)))
            }
            4 => {
                self.account(8)?;
                let raw: [u8; 8] = self.take(8)?.try_into().map_err(|_| E::Malformed)?;
                let n = f64::from_bits(u64::from_be_bytes(raw));
                if !n.is_finite() {
                    return Err(E::Malformed);
                }
                Ok(V::Float64(n))
            }
            5 => {
                let raw = self.blob(MAX_PAYLOAD)?;
                let s = std::str::from_utf8(raw).map_err(|_| E::Malformed)?;
                Ok(V::Text(s.into()))
            }
            6 => Ok(V::Bytes(self.blob(MAX_PAYLOAD)?.to_vec())),
            7 => {
                let n = self.count()?;
                if n > MAX_NODES - self.nodes {
                    return Err(E::Limit);
                }
                if n > self.remaining.len() {
                    return Err(E::Malformed);
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push(self.value(depth + 1)?);
                }
                Ok(V::List(items))
            }
            8 => {
                let n = self.count()?;
                if n > MAX_FIELDS || n > MAX_NODES - self.nodes {
                    return Err(E::Limit);
                }
                let mut fields = BTreeMap::new();
                let mut previous: Option<&str> = None;
                for _ in 0..n {
                    let key =
                        std::str::from_utf8(self.blob(MAX_KEY_BYTES)?).map_err(|_| E::Malformed)?;
                    if previous.is_some_and(|p| p >= key) {
                        return Err(E::Noncanonical);
                    }
                    previous = Some(key);
                    fields.insert(key.to_owned(), self.value(depth + 1)?);
                }
                Ok(V::Record(fields))
            }
            _ => Err(E::Malformed),
        }
    }
}

fn encode(value: &ContractValue) -> Result<Vec<u8>, CapabilityWireError> {
    let mut out = MAGIC.to_vec();
    write_value(&mut out, value);
    if out.len() > MAX_CAPABILITY_FRAME_BYTES {
        return Err(CapabilityWireError::Limit);
    }
    Ok(out)
}

fn decode(frame: &[u8]) -> Result<ContractValue, CapabilityWireError> {
    use CapabilityWireError as E;
    if frame.len() > MAX_CAPABILITY_FRAME_BYTES {
        return Err(E::Limit);
    }
    let remaining = frame.strip_prefix(MAGIC).ok_or(E::Version)?;
    let mut reader = Reader {
        remaining,
        nodes: 0,
        payload: 0,
    };
    let value = reader.value(0)?;
    if !reader.remaining.is_empty() {
        return Err(E::Noncanonical);
    }
    Ok(value)
}

impl CapabilityContract {
    /// A single bounded CV01 frame. Caller selects and retains the exact contract.
    pub fn encode_input_frame(
        &self,
        value: &ContractValue,
    ) -> Result<Vec<u8>, CapabilityWireError> {
        self.validate_input_value(value)?;
        encode(value)
    }

    pub fn encode_output_frame(
        &self,
        value: &ContractValue,
    ) -> Result<Vec<u8>, CapabilityWireError> {
        self.validate_output_value(value)?;
        encode(value)
    }

    pub fn decode_input_frame(&self, frame: &[u8]) -> Result<ContractValue, CapabilityWireError> {
        self.validate().map_err(CapabilityValueError::from)?;
        let value = decode(frame)?;
        self.validate_input_value(&value)?;
        Ok(value)
    }

    pub fn decode_output_frame(&self, frame: &[u8]) -> Result<ContractValue, CapabilityWireError> {
        self.validate().map_err(CapabilityValueError::from)?;
        let value = decode(frame)?;
        self.validate_output_value(&value)?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CAPABILITY_CONTRACT_VERSION, ContractField, ContractType, NetworkRequirement,
        RuntimeRequirements, StorageRequirement,
    };
    use ContractType as T;
    use ContractValue as V;

    fn field(name: &str, data_type: T) -> ContractField {
        ContractField {
            name: name.into(),
            description: "fixture".into(),
            data_type,
            unit: None,
        }
    }

    fn contract(ty: T) -> CapabilityContract {
        CapabilityContract {
            schema_version: CAPABILITY_CONTRACT_VERSION,
            capability_id: "wire-test".into(),
            revision: 1,
            description: "wire test".into(),
            inputs: vec![field("value", ty.clone())],
            outputs: vec![field("result", ty)],
            dependencies: vec![],
            runtime: RuntimeRequirements {
                network: NetworkRequirement::None,
                storage: StorageRequirement::None,
                minimum_memory_bytes: None,
                maximum_duration_ms: None,
            },
        }
    }

    fn record(name: &str, value: V) -> V {
        V::Record(BTreeMap::from([(name.into(), value)]))
    }

    #[test]
    fn golden_integer_frame_is_exact_and_big_endian() {
        let c = contract(T::Integer {
            minimum: i64::MIN,
            maximum: i64::MAX,
        });
        let value = record("value", V::Integer(i64::MIN));
        let expected = b"CV01\x08\0\0\0\x01\0\0\0\x05value\x03\x80\0\0\0\0\0\0\0";
        assert_eq!(c.encode_input_frame(&value).unwrap(), expected);
        assert_eq!(c.decode_input_frame(expected).unwrap(), value);
        for n in [i64::MAX, 9_007_199_254_740_993, -9_007_199_254_740_993] {
            let value = record("result", V::Integer(n));
            assert_eq!(
                c.decode_output_frame(&c.encode_output_frame(&value).unwrap())
                    .unwrap(),
                value
            );
        }
    }

    #[test]
    fn nested_values_round_trip_without_coercion() {
        let c = contract(T::List {
            item: Box::new(T::Record {
                fields: vec![
                    field("binary", T::Bytes),
                    field("text", T::Text),
                    field("enabled", T::Boolean),
                    field(
                        "optional",
                        T::Nullable {
                            value: Box::new(T::Text),
                        },
                    ),
                    field("float", T::Float64),
                ],
            }),
        });
        let value = record(
            "value",
            V::List(vec![V::Record(BTreeMap::from([
                ("binary".into(), V::Bytes(vec![0, 255, 128])),
                ("text".into(), V::Text("caf\u{e9}\u{1f600}\0".into())),
                ("enabled".into(), V::Boolean(true)),
                ("optional".into(), V::Null),
                ("float".into(), V::Float64(-0.0)),
            ]))]),
        );
        let wire = c.encode_input_frame(&value).unwrap();
        let decoded = c.decode_input_frame(&wire).unwrap();
        assert_eq!(decoded, value);
        assert_eq!(c.encode_input_frame(&decoded).unwrap(), wire);
        let V::Record(root) = decoded else {
            panic!("root")
        };
        let V::List(rows) = &root["value"] else {
            panic!("list")
        };
        let V::Record(row) = &rows[0] else {
            panic!("record")
        };
        let V::Float64(n) = row["float"] else {
            panic!("float")
        };
        assert_eq!(n.to_bits(), (-0.0f64).to_bits());
        assert_eq!(decode(b"CV01\x01").unwrap(), V::Boolean(false));
    }

    #[test]
    fn malformed_frames_reject_truncation_unknown_tags_and_trailing_data() {
        let c = contract(T::Text);
        let valid = c
            .encode_input_frame(&record("value", V::Text("sample".into())))
            .unwrap();
        for n in 0..valid.len() {
            assert!(c.decode_input_frame(&valid[..n]).is_err(), "prefix {n}");
        }
        let mut trailing = valid.clone();
        trailing.push(0);
        assert_eq!(
            c.decode_input_frame(&trailing),
            Err(CapabilityWireError::Noncanonical)
        );
        assert_eq!(decode(b"CV02\0"), Err(CapabilityWireError::Version));
        assert_eq!(decode(b"CV01\xff"), Err(CapabilityWireError::Malformed));
        assert_eq!(
            decode(b"CV01\x05\0\0\0\x01\xff"),
            Err(CapabilityWireError::Malformed)
        );
        assert_eq!(
            decode(b"CV01\x04\x7f\xf0\0\0\0\0\0\0"),
            Err(CapabilityWireError::Malformed)
        );
    }

    #[test]
    fn record_order_and_duplicate_keys_are_strict() {
        for raw in [
            b"CV01\x08\0\0\0\x02\0\0\0\x01a\0\0\0\0\x01a\0",
            b"CV01\x08\0\0\0\x02\0\0\0\x01b\0\0\0\0\x01a\0",
        ] {
            assert_eq!(decode(raw), Err(CapabilityWireError::Noncanonical));
        }
    }

    #[test]
    fn rejects_declared_size_attacks_before_allocating() {
        assert_eq!(
            decode(b"CV01\x06\xff\xff\xff\xff"),
            Err(CapabilityWireError::Limit)
        );
        assert_eq!(
            decode(b"CV01\x07\xff\xff\xff\xff"),
            Err(CapabilityWireError::Limit)
        );
        assert_eq!(
            decode(b"CV01\x08\0\0\0\x21"),
            Err(CapabilityWireError::Limit)
        );
        assert_eq!(
            decode(&vec![0; MAX_CAPABILITY_FRAME_BYTES + 1]),
            Err(CapabilityWireError::Limit)
        );
        let mut deep = MAGIC.to_vec();
        for _ in 0..MAX_DEPTH + 1 {
            deep.extend_from_slice(b"\x07\0\0\0\x01");
        }
        deep.push(0);
        assert_eq!(decode(&deep), Err(CapabilityWireError::Limit));
    }

    #[test]
    fn both_directions_require_contract_validation() {
        let mut c = contract(T::Integer {
            minimum: 0,
            maximum: 10,
        });
        assert!(
            c.encode_input_frame(&record("value", V::Integer(11)))
                .is_err()
        );
        let raw = encode(&record("value", V::Integer(11))).unwrap();
        assert!(matches!(
            c.decode_input_frame(&raw),
            Err(CapabilityWireError::Value(CapabilityValueError::Range(_)))
        ));
        let raw = c
            .encode_input_frame(&record("value", V::Integer(1)))
            .unwrap();
        assert!(c.decode_output_frame(&raw).is_err());
        c.schema_version = 0;
        assert!(matches!(
            c.decode_input_frame(&raw),
            Err(CapabilityWireError::Value(CapabilityValueError::Contract(
                _
            )))
        ));
    }

    #[test]
    fn maximum_valid_payload_round_trips() {
        let c = contract(T::Bytes);
        let value = record("value", V::Bytes(vec![0x7f; MAX_PAYLOAD - 5]));
        let wire = c.encode_input_frame(&value).unwrap();
        assert_eq!(c.decode_input_frame(&wire).unwrap(), value);
    }
}
