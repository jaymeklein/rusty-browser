//! The few protocol buffer rules needed to read a CRX3 header: varints and length-delimited
//! fields, skipping everything else.

/// One field of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed64,
    Fixed32,
}

/// Read every top-level field of `buf`, or `None` when it is malformed.
pub fn fields(mut buf: &[u8]) -> Option<Vec<(u64, Value<'_>)>> {
    let mut out = Vec::new();
    while !buf.is_empty() {
        let key = varint(&mut buf)?;
        let number = key >> 3;
        let value = match key & 7 {
            0 => Value::Varint(varint(&mut buf)?),
            1 => {
                buf = buf.get(8..)?;
                Value::Fixed64
            }
            2 => {
                let len = usize::try_from(varint(&mut buf)?).ok()?;
                let bytes = buf.get(..len)?;
                buf = &buf[len..];
                Value::Bytes(bytes)
            }
            5 => {
                buf = buf.get(4..)?;
                Value::Fixed32
            }
            _ => return None,
        };
        out.push((number, value));
    }
    Some(out)
}

fn varint(buf: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = buf.split_first()?;
        *buf = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Writing, for building test packages.
#[cfg(any(test, feature = "testing"))]
pub fn put_bytes(out: &mut Vec<u8>, number: u64, bytes: &[u8]) {
    put_varint(out, (number << 3) | 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

#[cfg(any(test, feature = "testing"))]
pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_05_reads_fields_and_skips_unknown_ones() {
        let mut buf = Vec::new();
        put_bytes(&mut buf, 2, b"abc");
        put_varint(&mut buf, 3 << 3);
        put_varint(&mut buf, 300);
        buf.extend_from_slice(&[(4 << 3) | 5, 1, 2, 3, 4]);
        put_bytes(&mut buf, 10000, b"signed");
        let read = fields(&buf).expect("parse");
        assert_eq!(
            read,
            vec![
                (2, Value::Bytes(b"abc")),
                (3, Value::Varint(300)),
                (4, Value::Fixed32),
                (10000, Value::Bytes(b"signed")),
            ]
        );
    }

    #[test]
    fn ext_05_malformed_input_is_rejected() {
        assert_eq!(fields(&[0x12, 0x05, b'a']), None, "length past the end");
        assert_eq!(fields(&[0x80]), None, "unterminated varint");
        assert_eq!(fields(&[(1 << 3) | 3]), None, "group wire type");
    }
}
