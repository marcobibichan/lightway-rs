use std::error::Error;
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};

pub const VLESS_VERSION: u8 = 0;
pub const COMMAND_TCP: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VlessAddress {
    Ipv4(Ipv4Addr),
    Domain(String),
    Ipv6(Ipv6Addr),
}

impl VlessAddress {
    pub fn hostname(&self) -> String {
        match self {
            Self::Ipv4(address) => address.to_string(),
            Self::Domain(domain) => domain.clone(),
            Self::Ipv6(address) => address.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VlessRequest {
    pub host: String,
    pub port: u16,
    pub address: VlessAddress,
    pub header_len: usize,
    pub initial_payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VlessError {
    UnsupportedVersion(u8),
    UuidMismatch,
    NonZeroAddons(u8),
    UnsupportedCommand(u8),
    UnsupportedAddressType(u8),
    InvalidDomain,
    ParserFinished,
}

impl fmt::Display for VlessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported VLESS version: {version}")
            }
            Self::UuidMismatch => formatter.write_str("VLESS UUID does not match"),
            Self::NonZeroAddons(length) => {
                write!(
                    formatter,
                    "VLESS addons are not supported (length: {length})"
                )
            }
            Self::UnsupportedCommand(command) => {
                write!(formatter, "unsupported VLESS command: {command}")
            }
            Self::UnsupportedAddressType(address_type) => {
                write!(formatter, "unsupported VLESS address type: {address_type}")
            }
            Self::InvalidDomain => formatter.write_str("invalid VLESS domain"),
            Self::ParserFinished => formatter.write_str("VLESS parser has already completed"),
        }
    }
}

impl Error for VlessError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseStatus {
    NeedMore,
    Complete(VlessRequest),
}

#[derive(Debug)]
pub struct VlessParser {
    expected_uuid: [u8; 16],
    header: Vec<u8>,
    finished: bool,
}

enum Inspection {
    Need(usize),
    Complete(usize),
}

impl VlessParser {
    pub fn new(expected_uuid: [u8; 16]) -> Self {
        Self {
            expected_uuid,
            header: Vec::with_capacity(38),
            finished: false,
        }
    }

    pub fn push(&mut self, mut input: &[u8]) -> Result<ParseStatus, VlessError> {
        if self.finished {
            return Err(VlessError::ParserFinished);
        }

        loop {
            match self.inspect()? {
                Inspection::Need(required_len) => {
                    let needed = required_len - self.header.len();
                    let taken = needed.min(input.len());
                    self.header.extend_from_slice(&input[..taken]);
                    input = &input[taken..];

                    if self.header.len() < required_len {
                        return Ok(ParseStatus::NeedMore);
                    }
                }
                Inspection::Complete(header_len) => {
                    let request = self.request(header_len, input)?;
                    self.finished = true;
                    return Ok(ParseStatus::Complete(request));
                }
            }
        }
    }

    fn inspect(&self) -> Result<Inspection, VlessError> {
        let bytes = &self.header;
        if bytes.is_empty() {
            return Ok(Inspection::Need(1));
        }
        if bytes[0] != VLESS_VERSION {
            return Err(VlessError::UnsupportedVersion(bytes[0]));
        }
        if bytes.len() < 17 {
            return Ok(Inspection::Need(17));
        }
        if bytes[1..17] != self.expected_uuid {
            return Err(VlessError::UuidMismatch);
        }
        if bytes.len() < 18 {
            return Ok(Inspection::Need(18));
        }
        if bytes[17] != 0 {
            return Err(VlessError::NonZeroAddons(bytes[17]));
        }
        if bytes.len() < 19 {
            return Ok(Inspection::Need(19));
        }
        if bytes[18] != COMMAND_TCP {
            return Err(VlessError::UnsupportedCommand(bytes[18]));
        }
        if bytes.len() < 22 {
            return Ok(Inspection::Need(22));
        }

        match bytes[21] {
            1 => Ok(self.at(26)),
            2 => {
                if bytes.len() < 23 {
                    return Ok(Inspection::Need(23));
                }
                let domain_len = bytes[22] as usize;
                if domain_len == 0 {
                    return Err(VlessError::InvalidDomain);
                }
                Ok(self.at(23 + domain_len))
            }
            3 => Ok(self.at(38)),
            address_type => Err(VlessError::UnsupportedAddressType(address_type)),
        }
    }

    fn at(&self, header_len: usize) -> Inspection {
        if self.header.len() < header_len {
            Inspection::Need(header_len)
        } else {
            Inspection::Complete(header_len)
        }
    }

    fn request(&self, header_len: usize, payload: &[u8]) -> Result<VlessRequest, VlessError> {
        let bytes = &self.header;
        let port = u16::from_be_bytes([bytes[19], bytes[20]]);
        let address = match bytes[21] {
            1 => {
                let mut octets = [0; 4];
                octets.copy_from_slice(&bytes[22..26]);
                VlessAddress::Ipv4(Ipv4Addr::from(octets))
            }
            2 => {
                let domain_len = bytes[22] as usize;
                let domain = std::str::from_utf8(&bytes[23..23 + domain_len])
                    .map_err(|_| VlessError::InvalidDomain)?;
                VlessAddress::Domain(domain.to_owned())
            }
            3 => {
                let mut octets = [0; 16];
                octets.copy_from_slice(&bytes[22..38]);
                VlessAddress::Ipv6(Ipv6Addr::from(octets))
            }
            _ => return Err(VlessError::UnsupportedAddressType(bytes[21])),
        };

        Ok(VlessRequest {
            host: address.hostname(),
            port,
            address,
            header_len,
            initial_payload: payload.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];

    fn header(address_type: u8, address: &[u8]) -> Vec<u8> {
        let mut bytes = vec![VLESS_VERSION];
        bytes.extend_from_slice(&UUID);
        bytes.extend_from_slice(&[0, COMMAND_TCP, 0x01, 0xbb, address_type]);
        bytes.extend_from_slice(address);
        bytes
    }

    fn domain_header(domain: &str) -> Vec<u8> {
        let mut address = vec![domain.len() as u8];
        address.extend_from_slice(domain.as_bytes());
        header(2, &address)
    }

    fn parse(bytes: &[u8]) -> Result<ParseStatus, VlessError> {
        VlessParser::new(UUID).push(bytes)
    }

    #[test]
    fn parses_domain_one_byte_at_a_time() {
        let header = domain_header("example.com");
        let mut parser = VlessParser::new(UUID);

        for byte in &header[..header.len() - 1] {
            assert!(matches!(parser.push(&[*byte]), Ok(ParseStatus::NeedMore)));
        }

        let ParseStatus::Complete(request) = parser.push(&header[header.len() - 1..]).unwrap()
        else {
            panic!("expected a complete request");
        };
        assert_eq!(request.host, "example.com");
        assert_eq!(request.port, 443);
        assert_eq!(request.header_len, header.len());
        assert!(request.initial_payload.is_empty());
    }

    #[test]
    fn parses_all_address_types() {
        let ParseStatus::Complete(ipv4) = parse(&header(1, &[192, 0, 2, 10])).unwrap() else {
            panic!("expected IPv4 request");
        };
        assert_eq!(ipv4.host, "192.0.2.10");
        assert_eq!(ipv4.header_len, 26);

        let ParseStatus::Complete(domain) = parse(&domain_header("example.com")).unwrap() else {
            panic!("expected domain request");
        };
        assert_eq!(domain.address, VlessAddress::Domain("example.com".into()));

        let mut ipv6_bytes = [0; 16];
        ipv6_bytes[..2].copy_from_slice(&[0x20, 0x01]);
        ipv6_bytes[2..4].copy_from_slice(&[0x0d, 0xb8]);
        ipv6_bytes[15] = 1;
        let ParseStatus::Complete(ipv6) = parse(&header(3, &ipv6_bytes)).unwrap() else {
            panic!("expected IPv6 request");
        };
        assert_eq!(ipv6.host, "2001:db8::1");
        assert_eq!(ipv6.header_len, 38);
    }

    #[test]
    fn returns_payload_from_the_same_chunk() {
        let mut bytes = domain_header("example.com");
        let header_len = bytes.len();
        bytes.extend_from_slice(b"first payload");

        let ParseStatus::Complete(request) = parse(&bytes).unwrap() else {
            panic!("expected a complete request");
        };
        assert_eq!(request.header_len, header_len);
        assert_eq!(request.initial_payload, b"first payload");
    }

    #[test]
    fn rejects_wrong_uuid_and_addons() {
        let mut wrong_uuid = domain_header("example.com");
        wrong_uuid[1] ^= 0xff;
        assert_eq!(parse(&wrong_uuid), Err(VlessError::UuidMismatch));

        let mut addons = domain_header("example.com");
        addons[17] = 1;
        assert_eq!(parse(&addons), Err(VlessError::NonZeroAddons(1)));
    }

    #[test]
    fn rejects_unsupported_commands_and_version() {
        for command in [2, 3, 4, 0, 255] {
            let mut bytes = domain_header("example.com");
            bytes[18] = command;
            assert_eq!(parse(&bytes), Err(VlessError::UnsupportedCommand(command)));
        }

        let mut wrong_version = domain_header("example.com");
        wrong_version[0] = 1;
        assert_eq!(
            parse(&wrong_version),
            Err(VlessError::UnsupportedVersion(1))
        );
    }

    #[test]
    fn truncated_headers_need_more_input() {
        let header = domain_header("example.com");
        for end in 0..header.len() {
            assert!(
                matches!(parse(&header[..end]), Ok(ParseStatus::NeedMore)),
                "prefix of {end} bytes should be incomplete"
            );
        }
    }
}
