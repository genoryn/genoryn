//! Decode with the same Winterfell types and wire format, growing collections
//! only as their elements are decoded. A length is never a capacity hint.
use winter_utils::{ByteReader, Deserializable, DeserializationError as Error, SliceReader};
use winterfell::Proof;

struct Reader<'a>(SliceReader<'a>);

impl ByteReader for Reader<'_> {
    fn read_u8(&mut self) -> Result<u8, Error> {
        self.0.read_u8()
    }

    fn peek_u8(&self) -> Result<u8, Error> {
        self.0.peek_u8()
    }

    fn read_slice(&mut self, n: usize) -> Result<&[u8], Error> {
        self.0.read_slice(n)
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.0.read_array()
    }

    fn check_eor(&self, n: usize) -> Result<(), Error> {
        self.0.check_eor(n)
    }

    fn has_more_bytes(&self) -> bool {
        self.0.has_more_bytes()
    }

    fn read_many<D: Deserializable>(&mut self, n: usize) -> Result<Vec<D>, Error> {
        let mut values = Vec::new();
        for _ in 0..n {
            let element = D::read_from(self)?;
            values
                .try_reserve(1)
                .map_err(|_| Error::InvalidValue("insufficient memory".into()))?;
            values.push(element);
        }
        Ok(values)
    }
}

pub(super) fn decode(input: &[u8]) -> Result<Proof, Error> {
    // Preserve read_from_bytes behavior, including the existing handling of trailing bytes.
    Proof::read_from(&mut Reader(SliceReader::new(input)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winter_utils::Serializable;

    #[test]
    fn collection_reads_match_for_complete_and_short_data() {
        for len in [0, 1, 3, 7, 16, 31, 256] {
            let data = vec![0x33u8; len].to_bytes();
            for end in 0..=data.len() {
                let bytes = &data[..end];
                assert_eq!(
                    Vec::<u8>::read_from_bytes(bytes).ok(),
                    Vec::<u8>::read_from(&mut Reader(SliceReader::new(bytes))).ok()
                );
            }
        }
    }

    #[test]
    fn short_sequence_fails_before_allocating_for_unread_elements() {
        let mut reader = Reader(SliceReader::new(&[1, 2]));
        assert!(matches!(
            reader.read_many::<u8>(usize::MAX),
            Err(Error::UnexpectedEOF)
        ));
    }
}
