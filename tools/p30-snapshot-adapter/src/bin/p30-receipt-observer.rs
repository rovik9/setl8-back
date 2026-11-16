use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::io::{Read, Write};
// Decision projection only. Recursively reject duplicate fields and every float.
struct Unique;
impl<'de> DeserializeSeed<'de> for Unique {
    type Value = Value;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Unique {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unique integer JSON projection")
    }
    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(Number::from(v)))
    }
    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(Number::from(v)))
    }
    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.into()))
    }
    fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = a.next_element_seed(Unique)? {
            if out.len() >= 2048 {
                return Err(serde::de::Error::custom("array_limit"));
            }
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = a.next_key::<String>()? {
            if out.len() >= 128 || out.contains_key(&k) {
                return Err(serde::de::Error::custom("duplicate_or_map_limit"));
            }
            out.insert(k, a.next_value_seed(Unique)?);
        }
        Ok(Value::Object(out))
    }
}
fn main() {
    let result = (|| -> anyhow::Result<Value> {
        let mut b = Vec::new();
        std::io::stdin()
            .take((setl8_p30_snapshot_adapter::receipt::LIMIT + 1) as u64)
            .read_to_end(&mut b)?;
        anyhow::ensure!(
            b.len() <= setl8_p30_snapshot_adapter::receipt::LIMIT,
            "receipt_limit"
        );
        let mut d = serde_json::Deserializer::from_slice(&b);
        let value = Unique.deserialize(&mut d)?;
        d.end()?;
        let r = serde_json::from_value(value)?;
        setl8_p30_snapshot_adapter::receipt::observe(&r)
    })();
    match result {
        Ok(v) => {
            let b = serde_json::to_vec(&v).expect("json");
            std::io::stdout().write_all(&b).expect("stdout");
        }
        Err(e) => {
            eprintln!("receipt_unknown: {e}");
            std::process::exit(1);
        }
    }
}
