//! Minimal incremental SSE decoder. Works on raw bytes so that a multi-byte
//! UTF-8 character split across network chunks is never corrupted.

/// Upper bound for one unterminated line / one event.
const MAX_PENDING: usize = 1 << 20;

#[derive(Default)]
pub struct SseDecoder {
    line: Vec<u8>,
    data: String,
}

impl SseDecoder {
    /// Feed one chunk; returns the `data` payload of every completed event.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<String>, &'static str> {
        let mut events = Vec::new();
        for &b in chunk {
            if b != b'\n' {
                self.line.push(b);
            } else {
                let line = String::from_utf8_lossy(&self.line);
                let line = line.trim_end_matches('\r');
                if line.is_empty() {
                    if !self.data.is_empty() {
                        events.push(std::mem::take(&mut self.data));
                    }
                } else if let Some(rest) = line.strip_prefix("data:") {
                    if !self.data.is_empty() {
                        self.data.push('\n');
                    }
                    self.data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
                }
                self.line.clear();
            }
            if self.line.len() + self.data.len() > MAX_PENDING {
                return Err("SSE event too large");
            }
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multibyte_split_across_chunks() {
        let frame = "event: status\r\ndata: {\"title\":\"翠いカナリア\"}\r\n\r\n: hb\n\n".as_bytes();
        for cut in 0..frame.len() {
            let mut dec = SseDecoder::default();
            let mut out = dec.push(&frame[..cut]).unwrap();
            out.extend(dec.push(&frame[cut..]).unwrap());
            assert_eq!(out, vec!["{\"title\":\"翠いカナリア\"}".to_string()], "cut {cut}");
        }
    }
}
