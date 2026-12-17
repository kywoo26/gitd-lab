//! 같은 바이트를 요청 한 줄과 응답 한 프레임으로 각각 읽는다. 파싱 오류는 정상 결과다.

#![no_main]

use gitd_proto::frame::{self, Frame};
use gitd_proto::request::{self, Request};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut input = data;
    if let Ok(Some(Ok(parsed))) = request::read(&mut input) {
        assert_eq!(Request::parse(parsed.to_line().as_bytes()), Ok(parsed));
    }

    let mut input = data;
    if let Ok(frame) = frame::read_frame(&mut input) {
        // 다음 프레임에 속한 바이트는 남아 있어야 한다.
        let body_len = match frame {
            Frame::Data(_, bytes) => bytes.len(),
            _ => 0,
        };
        let lf = data.iter().position(|&byte| byte == b'\n');
        assert_eq!(lf.map(|i| i + 1 + body_len), Some(data.len() - input.len()));
    }
});
