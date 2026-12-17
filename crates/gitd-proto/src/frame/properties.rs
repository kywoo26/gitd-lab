use std::io::ErrorKind;

use proptest::prelude::*;

use super::{Frame, MAX_DATA_BYTES, Route, Stream, read_frame, write_data, write_exit};

proptest! {
    #[test]
    fn binary_data_and_exit_round_trip(
        stream in prop_oneof![Just(Stream::Stdout), Just(Stream::Stderr)],
        bytes in proptest::collection::vec(any::<u8>(), 1..=64),
        code in any::<i32>(),
        route in prop_oneof![Just(Route::Native), Just(Route::Git)],
    ) {
        let mut wire = Vec::new();
        write_data(&mut wire, stream, &bytes)?;
        // Every cut inside the header or the binary payload leaves an incomplete frame.
        for cut in 0..wire.len() {
            let result = read_frame(&mut &wire[..cut]);
            prop_assert!(
                result.is_err_and(|e| e.kind() == ErrorKind::UnexpectedEof),
                "cut at {}", cut
            );
        }

        write_exit(&mut wire, code, route)?;
        let mut input = wire.as_slice();
        prop_assert_eq!(read_frame(&mut input)?, Frame::Data(stream, bytes));
        prop_assert_eq!(read_frame(&mut input)?, Frame::Exit { code, route });
        prop_assert!(input.is_empty());
    }

    #[test]
    fn oversized_length_is_invalid_before_reading_the_body(
        len in MAX_DATA_BYTES + 1..=2 * MAX_DATA_BYTES,
    ) {
        let header = format!("{{\"stream\":\"stdout\",\"len\":{len}}}\n");
        let result = read_frame(&mut header.as_bytes());
        prop_assert!(result.is_err_and(|e| e.kind() == ErrorKind::InvalidData));
    }
}
