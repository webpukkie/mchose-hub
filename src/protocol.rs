pub const REPORT_ID: u8 = 0x55;
pub const DATA_LEN: usize = 63;
pub const TYPE_REQUEST: [u8; 2] = [0x00, 0x01];
pub const TYPE_RESPONSE: [u8; 2] = [0x00, 0x01];
pub const TYPE_SET: [u8; 2] = [0x00, 0x02];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub mtype: [u8; 2],
    pub cmd: u8,
    pub body: Vec<u8>,
}

pub fn checksum(flags: u8, length: u8, mtype: [u8; 2], cmd: u8, body: &[u8]) -> u8 {
    if flags != 1 {
        return 0;
    }
    let mut value = flags ^ length ^ mtype[0] ^ mtype[1] ^ cmd;
    for byte in body {
        value ^= *byte;
    }
    value
}

pub fn build_frame(mtype: [u8; 2], cmd: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    if body.len() + 8 > DATA_LEN {
        return Err(format!("frame body is too large: {} bytes", body.len()));
    }
    let length = (body.len() + 1) as u8;
    let mut frame = vec![0; DATA_LEN];
    frame[0] = 0xaa;
    frame[1] = 0x01;
    frame[2] = 0;
    frame[3] = length;
    frame[4] = mtype[0];
    frame[5] = mtype[1];
    frame[6] = cmd;
    frame[7..7 + body.len()].copy_from_slice(body);
    frame[7 + body.len()] = checksum(0, length, mtype, cmd, body);
    Ok(frame)
}

pub fn parse_frame(data: &[u8]) -> Option<Frame> {
    if data.len() < 8 || data[0] != 0xaa || data[1] != 0x01 {
        return None;
    }
    let length = data[3] as usize;
    if length < 1 {
        return None;
    }
    let end = 6 + length;
    if end >= data.len() {
        return None;
    }
    let mtype = [data[4], data[5]];
    let cmd = data[6];
    let body = &data[7..end];
    if data[end] != checksum(data[2], data[3], mtype, cmd, body) {
        return None;
    }
    Some(Frame {
        mtype,
        cmd,
        body: body.to_vec(),
    })
}

pub fn parse_report(report: &[u8]) -> Option<Frame> {
    if report.first() != Some(&REPORT_ID) {
        return None;
    }
    parse_frame(&report[1..])
}

pub fn has_report_id(descriptor: &[u8], wanted: u8) -> bool {
    let mut index = 0;
    while index < descriptor.len() {
        let prefix = descriptor[index];
        if prefix == 0xfe {
            if index + 1 >= descriptor.len() {
                break;
            }
            index += 3 + descriptor[index + 1] as usize;
            continue;
        }
        let size = match prefix & 3 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        if (prefix & 0xfc) == 0x84
            && size >= 1
            && index + 1 < descriptor.len()
            && descriptor[index + 1] == wanted
        {
            return true;
        }
        index += 1 + size;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_reference_example() {
        assert_eq!(checksum(1, 3, [0, 1], 0x0c, &[2]), 0x0d);
        assert_eq!(checksum(0, 3, [0, 1], 0x0c, &[2]), 0);
    }

    #[test]
    fn frame_round_trip() {
        let frame = build_frame(TYPE_REQUEST, 0x04, &[1, 253]).unwrap();
        assert_eq!(frame.len(), DATA_LEN);
        assert_eq!(&frame[..9], &[0xaa, 0x01, 0, 3, 0, 1, 0x04, 1, 253]);
        let parsed = parse_frame(&frame).unwrap();
        assert_eq!(parsed.mtype, TYPE_REQUEST);
        assert_eq!(parsed.cmd, 0x04);
        assert_eq!(parsed.body, vec![1, 253]);
    }

    #[test]
    fn report_round_trip() {
        let frame = build_frame(TYPE_RESPONSE, 0x0c, &[2]).unwrap();
        let mut report = vec![REPORT_ID];
        report.extend(frame);
        let parsed = parse_report(&report).unwrap();
        assert_eq!(parsed.cmd, 0x0c);
        assert_eq!(parsed.body, vec![2]);
        assert!(parse_report(&report[1..]).is_none());
    }

    #[test]
    fn rejects_invalid_frames() {
        assert!(parse_frame(&[]).is_none());
        let mut frame = build_frame(TYPE_REQUEST, 0x0c, &[]).unwrap();
        frame[3] = 0;
        assert!(parse_frame(&frame).is_none());
        let mut frame = build_frame(TYPE_REQUEST, 0x0c, &[]).unwrap();
        frame[2] = 1;
        assert!(parse_frame(&frame).is_none());
    }

    #[test]
    fn finds_report_id_in_descriptor() {
        assert!(has_report_id(&[0x05, 0x01, 0x85, 0x55, 0x09, 0x01], 0x55));
        assert!(!has_report_id(&[0x85, 0x54, 0x09, 0x01], 0x55));
        assert!(!has_report_id(&[0xfe, 0x02, 0x85, 0x55], 0x55));
    }

    #[test]
    fn rejects_oversized_body() {
        assert!(build_frame(TYPE_SET, 0x18, &[0; 56]).is_err());
        assert!(build_frame(TYPE_SET, 0x18, &[0; 55]).is_ok());
    }
}
