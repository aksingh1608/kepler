//! Single UART byte per poll. Time is monotonic milliseconds since boot.
pub const ID: &str = "KEPLER-LASER 1";
#[derive(Default)]
pub struct Gate {
    since: Option<u64>,
    last: u64,
    cooldown: u64,
    line: [u8; 7],
    len: usize,
    invalid: bool,
    line_started: u64,
    clock: u64,
}

impl Gate {
    pub fn on(&self) -> bool {
        self.since.is_some()
    }

    pub fn tick(&mut self, now: u64) {
        // Discard the whole transaction on clock regression, partial-line
        // timeout or power expiry. A delayed suffix must never restart ON.
        if now < self.clock {
            self.fault();
            return;
        }
        self.clock = now;
        if let Some(start) = self.since {
            if now.saturating_sub(start) >= 12_000 {
                self.since = None;
                self.cooldown = now.saturating_add(2_000);
            } else if now.saturating_sub(self.last) >= 3_000 {
                self.since = None;
            }
            if !self.on() && self.len != 0 {
                self.fault();
            }
        }
        if self.len != 0 && now - self.line_started >= 100 {
            self.fault();
        }
    }

    pub fn fault(&mut self) {
        self.since = None;
        self.len = 0;
        self.invalid = true;
    }

    pub fn feed(&mut self, byte: u8, now: u64) -> Option<&'static str> {
        self.tick(now);
        if byte != b'\n' {
            if self.invalid {
                return None;
            }
            if self.len == 0 {
                self.line_started = now;
            }
            if self.len == self.line.len() {
                self.fault();
            } else {
                self.line[self.len] = byte;
                self.len += 1;
                let prefix = &self.line[..self.len];
                if ![b"ID\r".as_slice(), b"ON\r", b"OFF\r", b"STATUS\r"]
                    .iter()
                    .any(|command| command.starts_with(prefix))
                {
                    self.fault();
                }
            }
            return None;
        }
        let line = &self.line[..self.len];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        self.len = 0;
        let command = if self.invalid { &[][..] } else { line };
        self.invalid = false;
        Some(match command {
            b"ID" => ID,
            b"OFF" => {
                self.since = None;
                "OK"
            }
            b"STATUS" => {
                if self.on() {
                    "ON"
                } else {
                    "OFF"
                }
            }
            b"ON" if now >= self.cooldown => {
                self.since.get_or_insert(now);
                self.last = now;
                "OK"
            }
            _ => {
                self.since = None;
                "ERR"
            }
        })
    }
}
