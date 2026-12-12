//! ELM327 (and compatible: STN/OBDLink, Vgate, clones) protocol layer.
//! Pure logic over a `Transport`, so it is fully testable with a simulated adapter.
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObdError {
    Io(String),
    Timeout,
    NotElm,
    NoVehicle(String),
    Adapter(String),
    Protocol(String),
}
impl std::fmt::Display for ObdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ObdError::Io(e) => write!(
                f,
                "Connexion à l'adaptateur impossible ou interrompue ({e})."
            ),
            ObdError::Timeout => write!(f, "L'adaptateur ne répond pas (délai dépassé)."),
            ObdError::NotElm => write!(f, "Cet appareil ne répond pas comme un adaptateur ELM327."),
            ObdError::NoVehicle(e) => write!(f, "Le véhicule ne répond pas ({e}). Contact mis ?"),
            ObdError::Adapter(e) => write!(f, "Erreur de l'adaptateur : {e}."),
            ObdError::Protocol(e) => write!(f, "Réponse inattendue : {e}."),
        }
    }
}

/// Byte pipe to the adapter. `read_chunk` returns an empty vector when nothing arrived before the timeout.
pub trait Transport {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError>;
    fn read_chunk(&mut self, timeout: Duration) -> Result<Vec<u8>, ObdError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DtcKind {
    Stored,
    Pending,
    Permanent,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dtc {
    pub code: String,
    pub kind: DtcKind,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FreezeItem {
    pub name: String,
    pub value: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct ClearOutcome {
    /// false: 04 was sent but the car did not confirm (the clearing may or may not have happened).
    pub confirmed: bool,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Default)]
pub struct Reading {
    pub adapter: String,
    pub protocol: String,
    /// None when the MIL status could not be read.
    pub mil: Option<bool>,
    pub dtcs: Vec<Dtc>,
    pub vin: String,
    pub freeze: Vec<FreezeItem>,
    pub notes: Vec<String>,
}

/// One logical (reassembled) message from one ECU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub ecu: String,
    pub data: Vec<u8>,
}

const PROMPT: u8 = b'>';
const ERRORS: [&str; 15] = [
    "UNABLETOCONNECT",
    "BUSBUSY",
    "BUSERROR",
    "CANERROR",
    "BUFFERFULL",
    "FBERROR",
    "DATAERROR",
    "<DATAERROR",
    "<RXERROR",
    "LVRESET",
    "STOPPED",
    "ACTALERT",
    "ERR",
    "ERROR",
    "UNABLETOCONNECT.",
];

/// Splits a raw adapter answer (without the final prompt) into cleaned non-empty lines:
/// spaces removed, upper-cased, echo and status banners dropped.
pub fn clean_lines(raw: &str, cmd: &str) -> Vec<String> {
    let echo: String = cmd
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase();
    raw.split(['\r', '\n'])
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_whitespace() && *c != '\0' && *c != '>')
                .collect::<String>()
                .to_uppercase()
        })
        .filter(|l| !l.is_empty())
        .filter(|l| *l != echo)
        .filter(|l| !l.starts_with("SEARCHING") && !l.starts_with("BUSINIT"))
        .collect()
}

pub struct Elm<T: Transport> {
    t: T,
    pub version: String,
    /// Number of hex characters of a header (3 for 11-bit CAN, 8 for 29-bit CAN, 6 for legacy).
    header_len: usize,
    can: bool,
    pub protocol: String,
    timeout: Duration,
    /// Divides every wait (tests only; 1 in production).
    div: u32,
    fallback_done: bool,
    /// True once the mode 04 request has really been written to the adapter.
    sent_04: bool,
}

impl<T: Transport> Elm<T> {
    pub fn new(t: T) -> Self {
        Elm {
            t,
            version: String::new(),
            header_len: 3,
            can: true,
            protocol: String::new(),
            timeout: Duration::from_millis(2500),
            div: 1,
            fallback_done: false,
            sent_04: false,
        }
    }
    #[cfg(test)]
    pub fn with_speedup(mut self, div: u32) -> Self {
        self.div = div.max(1);
        self
    }
    #[cfg(test)]
    pub fn with_timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }

    /// Sends one command and returns the cleaned lines before the prompt. Handles answers split in
    /// several chunks, a prompt arriving alone, and adapters that keep echoing.
    pub fn command(&mut self, cmd: &str, timeout: Duration) -> Result<Vec<String>, ObdError> {
        if cmd.trim().is_empty() {
            return Err(ObdError::Adapter("commande vide refusée".into()));
        }
        // Drain stale bytes (late answers of a previous command).
        // Bounded: a port that never stops talking is not an ELM327.
        let purge_end = Instant::now() + Duration::from_millis(200) / self.div;
        let mut purged = 0usize;
        loop {
            let c = self.t.read_chunk(Duration::from_millis(1))?;
            if c.is_empty() {
                break;
            }
            purged += c.len();
            if purged > 4096 || Instant::now() > purge_end {
                return Err(ObdError::NotElm);
            }
        }
        self.t.write_all(format!("{cmd}\r").as_bytes())?;
        if cmd == "04" {
            self.sent_04 = true;
        }
        let deadline = Instant::now() + timeout / self.div;
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ObdError::Timeout);
            }
            let chunk = self.t.read_chunk(left.min(Duration::from_millis(500)))?;
            buf.extend_from_slice(&chunk);
            if buf.len() > 64 * 1024 {
                return Err(ObdError::Protocol("réponse trop longue".into()));
            }
            if buf.contains(&PROMPT) {
                break;
            }
        }
        let text = String::from_utf8_lossy(&buf);
        let lines = clean_lines(&text, cmd);
        for l in &lines {
            if l == "?" {
                return Err(ObdError::Adapter(format!("commande {cmd} non comprise")));
            }
        }
        Ok(lines)
    }

    /// Robust initialisation: reset, echo/linefeed/space off, headers on, automatic protocol.
    pub fn init(&mut self) -> Result<(), ObdError> {
        let mut last = ObdError::NotElm;
        let mut ok = false;
        for _ in 0..3 {
            // "AT" wakes a sleeping adapter. Never send a bare CR: an ELM327 would repeat its LAST command,
            // which could be the mode 04 (clear codes) of a previous session.
            let _ = self.command("AT", Duration::from_millis(800));
            match self.command("ATZ", Duration::from_millis(4000)) {
                Ok(lines) => {
                    if let Some(l) = lines
                        .iter()
                        .find(|l| l.contains("ELM") || l.contains("STN") || l.contains("OBDLINK"))
                    {
                        self.version = l.clone();
                        ok = true;
                        break;
                    }
                    // Some clones answer ATZ with nothing useful; ATI is more reliable.
                    if let Ok(l2) = self.command("ATI", Duration::from_millis(1500)) {
                        if let Some(l) = l2.iter().find(|l| {
                            l.contains("ELM") || l.contains("STN") || l.contains("OBDLINK")
                        }) {
                            self.version = l.clone();
                            ok = true;
                            break;
                        }
                    }
                    last = ObdError::NotElm;
                }
                Err(e) => last = e,
            }
        }
        if !ok {
            return Err(last);
        }
        for cmd in ["ATE0", "ATL0", "ATS0", "ATH1", "ATSTFF", "ATSP0"] {
            let mut done = false;
            for _ in 0..2 {
                match self.command(cmd, Duration::from_millis(2000)) {
                    Ok(l) if l.iter().any(|x| x == "OK") || l.is_empty() => {
                        done = true;
                        break;
                    }
                    Ok(_) => {
                        // Clones that ignore a setting: tolerate, but retry once.
                    }
                    Err(ObdError::Timeout) => {}
                    // Clones answering "?" to an optional setting (e.g. ATST) are tolerated.
                    Err(ObdError::Adapter(_)) if cmd != "ATH1" => break,
                    Err(e) => return Err(e),
                }
            }
            if !done && cmd == "ATH1" {
                return Err(ObdError::Adapter("l'adaptateur refuse ATH1".into()));
            }
        }
        Ok(())
    }

    /// Sends an OBD request (hex string like "03") and returns reassembled messages.
    /// Retries on BUSY/transient errors. `NO DATA` => `Ok(vec![])` (the ECU has nothing to say).
    pub fn request(&mut self, cmd: &str) -> Result<Vec<Message>, ObdError> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            // The first request triggers protocol search: allow much longer.
            let timeout = if self.protocol.is_empty() {
                Duration::from_secs(15)
            } else {
                self.timeout
            };
            let lines = match self.command(cmd, timeout) {
                Ok(l) => l,
                // Never resend a state-changing command (mode 04) after a timeout.
                Err(ObdError::Timeout) if attempt < 3 && cmd != "04" => continue,
                Err(e) => return Err(e),
            };
            if lines.iter().any(|l| l == "NODATA") {
                return Ok(vec![]);
            }
            if lines.iter().any(|l| l.contains("UNABLETOCONNECT")) {
                // Old clones (v1.5) sometimes fail the automatic search: force CAN 11/500, then ISO 9141-2.
                if self.protocol.is_empty() && !self.fallback_done && cmd != "04" {
                    self.fallback_done = true;
                    for p in ["ATSP6", "ATSP3"] {
                        let _ = self.command(p, Duration::from_millis(2000));
                        match self.command(cmd, Duration::from_secs(15) / self.div) {
                            Ok(l) if !l.iter().any(|x| x.contains("UNABLETOCONNECT")) => {
                                if self.protocol.is_empty() {
                                    self.detect_protocol();
                                }
                                return Ok(parse_messages(&l, self.header_len, self.can));
                            }
                            _ => {}
                        }
                    }
                    let _ = self.command("ATSP0", Duration::from_millis(2000));
                }
                return Err(ObdError::NoVehicle("UNABLE TO CONNECT".into()));
            }
            if let Some(e) = lines.iter().find(|l| ERRORS.contains(&l.as_str())) {
                if attempt < 3
                    && cmd != "04"
                    && matches!(
                        e.as_str(),
                        "BUSBUSY"
                            | "CANERROR"
                            | "BUFFERFULL"
                            | "FBERROR"
                            | "DATAERROR"
                            | "<DATAERROR"
                            | "<RXERROR"
                    )
                {
                    std::thread::sleep(Duration::from_millis(150));
                    continue;
                }
                return Err(ObdError::NoVehicle(e.clone()));
            }
            if self.protocol.is_empty() {
                self.detect_protocol();
            }
            return Ok(parse_messages(&lines, self.header_len, self.can));
        }
    }

    fn detect_protocol(&mut self) {
        if let Ok(l) = self.command("ATDPN", Duration::from_millis(1500)) {
            if let Some(p) = l.iter().find(|x| !x.is_empty()) {
                let p = p.trim_start_matches('A');
                self.protocol = p.to_string();
                match p {
                    "6" | "8" | "B" | "C" => {
                        self.can = true;
                        self.header_len = 3;
                    }
                    "7" | "9" => {
                        self.can = true;
                        self.header_len = 8;
                    }
                    _ => {
                        self.can = false;
                        self.header_len = 6;
                    }
                }
                if self.protocol.is_empty() {
                    self.protocol = "?".into();
                }
            }
        }
    }

    // ---- high level operations ----
    fn dtcs(
        &mut self,
        cmd: &str,
        resp: u8,
        kind: DtcKind,
        out: &mut Vec<Dtc>,
    ) -> Result<(), ObdError> {
        let msgs = self.request(cmd)?;
        for m in msgs.iter().filter(|m| m.data.first() == Some(&resp)) {
            for code in decode_dtcs(&m.data[1..], self.can) {
                if !out.iter().any(|d| d.code == code && d.kind == kind) {
                    out.push(Dtc { code, kind });
                }
            }
        }
        Ok(())
    }

    pub fn read_all(&mut self) -> Result<Reading, ObdError> {
        let mut r = Reading {
            adapter: self.version.clone(),
            ..Default::default()
        };
        // MIL status and count: also wakes the bus / detects the protocol.
        let msgs = self.request("0101")?;
        if msgs.is_empty() {
            return Err(ObdError::NoVehicle("NO DATA".into()));
        }
        r.mil = msgs
            .iter()
            .find(|m| m.data.starts_with(&[0x41, 0x01]) && m.data.len() >= 3)
            .map(|m| m.data[2] & 0x80 != 0);
        r.protocol = self.protocol.clone();
        self.dtcs("03", 0x43, DtcKind::Stored, &mut r.dtcs)?;
        self.dtcs("07", 0x47, DtcKind::Pending, &mut r.dtcs)?;
        if let Err(e) = self.dtcs("0A", 0x4A, DtcKind::Permanent, &mut r.dtcs) {
            r.notes.push(format!("mode 0A : {e}"));
        }
        match self.request("0902") {
            Ok(m) => r.vin = decode_vin(&m),
            Err(e) => r.notes.push(format!("VIN : {e}")),
        }
        if !r.dtcs.is_empty() {
            match self.freeze_frame() {
                Ok(f) => r.freeze = f,
                Err(e) => r.notes.push(format!("mode 02 : {e}")),
            }
        }
        Ok(r)
    }

    pub fn freeze_frame(&mut self) -> Result<Vec<FreezeItem>, ObdError> {
        let mut out = Vec::new();
        let first = self.request("020200").unwrap_or_default();
        if let Some(m) = first
            .iter()
            .find(|m| m.data.starts_with(&[0x42, 0x02]) && m.data.len() >= 5)
        {
            let codes = decode_dtcs(&m.data[3..5], false);
            if let Some(c) = codes.first() {
                out.push(FreezeItem {
                    name: "Code ayant déclenché".into(),
                    value: c.clone(),
                });
            }
        }
        for pid in [0x04u8, 0x05, 0x06, 0x07, 0x0B, 0x0C, 0x0D, 0x0F, 0x11] {
            let Ok(msgs) = self.request(&format!("02{pid:02X}00")) else {
                continue;
            };
            if let Some(m) = msgs
                .iter()
                .find(|m| m.data.len() >= 4 && m.data[0] == 0x42 && m.data[1] == pid)
            {
                if let Some(item) = decode_pid(pid, &m.data[3..]) {
                    out.push(item);
                }
            }
        }
        Ok(out)
    }

    /// Mode 04. Success if some ECU answers 44; "NO DATA" is reported as an error (nothing was confirmed).
    pub fn clear(&mut self) -> Result<ClearOutcome, ObdError> {
        // The protocol must be established by a harmless request: 04 never triggers a search or a fallback.
        if self.request("0101")?.is_empty() {
            return Err(ObdError::NoVehicle("NO DATA".into()));
        }
        let answer = self.request("04");
        // 04 must never be the last command sent: a stray CR would make the adapter repeat it.
        let _ = self.command("0101", Duration::from_millis(2000) / self.div);
        match answer {
            Ok(msgs) if msgs.iter().any(|m| m.data.first() == Some(&0x44)) => {
                Ok(ClearOutcome { confirmed: true, reason: String::new() })
            }
            Ok(_) => Ok(ClearOutcome {
                confirmed: false,
                reason: "l'effacement n'a pas été confirmé par le véhicule (contact mis, moteur coupé ?)".into(),
            }),
            // 04 may have reached the car although no answer came back: report it, do not hide it.
            Err(e) if self.sent_04 => Ok(ClearOutcome { confirmed: false, reason: e.to_string() }),
            Err(e) => Err(e),
        }
    }
}

fn hex_bytes(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Reassembles answers (headers on, spaces off). Supports single-frame CAN, multi-frame ISO-TP
/// ("10 xx / 21 ... / 22 ..."), the ELM "0:/1:" line format with byte-count line, and legacy
/// (J1850/ISO 9141/KWP) frames with a 3-byte header and a trailing checksum.
pub fn parse_messages(lines: &[String], header_len: usize, can: bool) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::new();
    // ELM "formatted" multi-line answer: "014" then "0:49020131..." "1:..."
    let mut formatted: Option<(String, usize, Vec<u8>)> = None;
    // ISO-TP reassembly state per ECU.
    let mut tp: Vec<(String, usize, Vec<u8>)> = Vec::new();
    for l in lines {
        if let Some((pfx, rest)) = l.split_once(':') {
            if pfx.len() == 1 && pfx.bytes().all(|b| b.is_ascii_hexdigit()) {
                if let (Some((_, _, data)), Some(b)) = (formatted.as_mut(), hex_bytes(rest)) {
                    data.extend(b);
                }
                continue;
            }
        }
        if l.len() == 3 && can && formatted.is_none() {
            if let Ok(n) = usize::from_str_radix(l, 16) {
                // Byte-count line of a formatted answer (only when it is not a bare 11-bit header).
                if n > 7 && n < 4096 {
                    formatted = Some((String::new(), n, Vec::new()));
                    continue;
                }
            }
        }
        if let Some((_, n, data)) = formatted.take() {
            let mut d = data;
            d.truncate(n);
            if !d.is_empty() {
                out.push(Message {
                    ecu: "ECU".into(),
                    data: d,
                });
            }
        }
        if l.len() <= header_len || !l.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let (ecu, body) = l.split_at(header_len);
        let Some(b) = hex_bytes(body) else { continue };
        if b.is_empty() {
            continue;
        }
        if !can {
            // Legacy: drop trailing checksum.
            if b.len() >= 2 {
                out.push(Message {
                    ecu: ecu.to_string(),
                    data: b[..b.len() - 1].to_vec(),
                });
            }
            continue;
        }
        match b[0] >> 4 {
            0 => {
                let n = (b[0] & 0x0F) as usize;
                if n >= 1 && n < b.len() {
                    out.push(Message {
                        ecu: ecu.to_string(),
                        data: b[1..=n].to_vec(),
                    });
                }
            }
            1 if b.len() >= 2 => {
                let n = (((b[0] & 0x0F) as usize) << 8) | b[1] as usize;
                tp.retain(|(e, _, _)| e != ecu);
                tp.push((ecu.to_string(), n, b[2..].to_vec()));
            }
            2 => {
                if let Some(pos) = tp.iter().position(|(e, _, _)| e == ecu) {
                    tp[pos].2.extend_from_slice(&b[1..]);
                    if tp[pos].2.len() >= tp[pos].1 {
                        let (e, n, mut d) = tp.remove(pos);
                        d.truncate(n);
                        out.push(Message { ecu: e, data: d });
                    }
                }
            }
            _ => {}
        }
    }
    if let Some((_, n, mut d)) = formatted {
        d.truncate(n);
        if !d.is_empty() {
            out.push(Message {
                ecu: "ECU".into(),
                data: d,
            });
        }
    }
    // Incomplete multi-frame messages are dropped (never guess).
    out
}

/// Decodes the DTC pairs of a mode 03/07/0A answer (service byte already removed).
/// CAN answers carry a leading count byte; legacy ones do not.
pub fn decode_dtcs(payload: &[u8], can: bool) -> Vec<String> {
    let body = if can && payload.len() % 2 == 1 {
        &payload[1..]
    } else {
        payload
    };
    let mut out = Vec::new();
    for p in body.as_chunks::<2>().0.iter() {
        if *p == [0, 0] {
            continue;
        }
        let letter = ['P', 'C', 'B', 'U'][(p[0] >> 6) as usize];
        out.push(format!(
            "{letter}{}{:X}{:02X}",
            (p[0] >> 4) & 3,
            p[0] & 0x0F,
            p[1]
        ));
    }
    out
}

pub fn decode_vin(msgs: &[Message]) -> String {
    let mut s = String::new();
    for m in msgs.iter().filter(|m| m.data.starts_with(&[0x49, 0x02])) {
        // 49 02 <index> then characters; zero padding is ignored.
        for &b in m.data.iter().skip(3) {
            if b.is_ascii_alphanumeric() {
                s.push(b as char);
            }
        }
    }
    let s: String = s.to_uppercase();
    if s.len() > 17 {
        s[s.len() - 17..].to_string()
    } else {
        s
    }
}

pub fn decode_pid(pid: u8, d: &[u8]) -> Option<FreezeItem> {
    let a = *d.first()? as f64;
    let (name, value) = match pid {
        0x04 => ("Charge moteur", format!("{:.0} %", a * 100.0 / 255.0)),
        0x05 => (
            "Température liquide de refroidissement",
            format!("{:.0} °C", a - 40.0),
        ),
        0x06 => (
            "Correction carburant court terme",
            format!("{:.1} %", (a - 128.0) * 100.0 / 128.0),
        ),
        0x07 => (
            "Correction carburant long terme",
            format!("{:.1} %", (a - 128.0) * 100.0 / 128.0),
        ),
        0x0B => ("Pression collecteur", format!("{a:.0} kPa")),
        0x0C => {
            let b = *d.get(1)? as f64;
            (
                "Régime moteur",
                format!("{:.0} tr/min", (a * 256.0 + b) / 4.0),
            )
        }
        0x0D => ("Vitesse", format!("{a:.0} km/h")),
        0x0F => (
            "Température d'air d'admission",
            format!("{:.0} °C", a - 40.0),
        ),
        0x11 => (
            "Position du papillon",
            format!("{:.0} %", a * 100.0 / 255.0),
        ),
        _ => return None,
    };
    Some(FreezeItem {
        name: name.into(),
        value,
    })
}

#[cfg(test)]
pub mod emulator {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    /// Simulated adapter: command -> raw answer (already containing `\r` and the final `>`).
    pub struct Emu {
        pub script: HashMap<String, String>,
        pub queue: VecDeque<Vec<u8>>,
        pub echo: bool,
        pub chunk: usize,
        pub sent: Vec<String>,
        pub dead: bool,
        /// (protocol selected by ATSPx, command) -> answer, checked before `script`.
        pub proto_script: HashMap<(String, String), String>,
        pub proto: String,
    }
    impl Emu {
        pub fn new(pairs: &[(&str, &str)]) -> Self {
            Emu {
                script: pairs
                    .iter()
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .collect(),
                queue: VecDeque::new(),
                echo: false,
                chunk: 1000,
                sent: vec![],
                dead: false,
                proto_script: HashMap::new(),
                proto: "0".into(),
            }
        }
    }
    impl Transport for Emu {
        fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
            let cmd = String::from_utf8_lossy(data).trim().to_string();
            self.sent.push(cmd.clone());
            if self.dead {
                return Ok(());
            }
            if let Some(p) = cmd.strip_prefix("ATSP") {
                self.proto = p.to_string();
            }
            let ans = self
                .proto_script
                .get(&(self.proto.clone(), cmd.clone()))
                .or_else(|| self.script.get(&cmd))
                .cloned()
                .unwrap_or_else(|| "?\r\r>".to_string());
            let full = if self.echo {
                format!("{cmd}\r{ans}")
            } else {
                ans
            };
            for c in full.as_bytes().chunks(self.chunk) {
                self.queue.push_back(c.to_vec());
            }
            Ok(())
        }
        fn read_chunk(&mut self, _t: Duration) -> Result<Vec<u8>, ObdError> {
            Ok(self.queue.pop_front().unwrap_or_default())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::emulator::Emu;
    use super::*;

    fn base() -> Vec<(&'static str, &'static str)> {
        vec![
            ("", "\r>"),
            ("ATZ", "\r\rELM327 v1.5\r\r>"),
            ("ATE0", "OK\r\r>"),
            ("ATL0", "OK\r\r>"),
            ("ATS0", "OK\r\r>"),
            ("ATH1", "OK\r\r>"),
            ("ATSP0", "OK\r\r>"),
            ("ATDPN", "A6\r\r>"),
            ("0101", "SEARCHING...\r7E8 06 41 01 82 07 E5 00\r\r>"),
        ]
    }
    fn elm(extra: &[(&'static str, &'static str)]) -> Elm<Emu> {
        let mut p = base();
        p.extend_from_slice(extra);
        // Later entries override earlier ones.
        Elm::new(Emu::new(&p)).with_timeout(Duration::from_millis(200))
    }

    #[test]
    fn cleans_echo_banner_and_spaces() {
        let l = clean_lines("03\rSEARCHING...\r7E8 06 43 02 01 33\r\r", "03");
        assert_eq!(l, vec!["7E80643020133"]);
    }
    #[test]
    fn decodes_dtc_letters() {
        assert_eq!(
            decode_dtcs(&[0x01, 0x33, 0xC1, 0x00, 0x00, 0x00], true),
            vec!["P0133", "U0100"]
        );
        assert_eq!(decode_dtcs(&[0x41, 0x23], false), vec!["C0123"]);
        assert_eq!(decode_dtcs(&[0x81, 0x23], false), vec!["B0123"]);
        assert!(decode_dtcs(&[0, 0, 0, 0], false).is_empty());
    }
    #[test]
    fn single_frame_can() {
        let m = parse_messages(&["7E80443020133".into()], 3, true);
        assert_eq!(
            m,
            vec![Message {
                ecu: "7E8".into(),
                data: vec![0x43, 0x02, 0x01, 0x33][..].to_vec()
            }]
        );
    }
    #[test]
    fn multi_frame_can_interleaved_ecus() {
        let lines: Vec<String> = [
            "7E810134902014A31",
            "7E021AAAAAAAAAA",
            "7E8214D4A4E4B4C4D4E",
            "7E8224F505152535455",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let m = parse_messages(&lines, 3, true);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].data.len(), 19);
        assert_eq!(&m[0].data[..3], &[0x49, 0x02, 0x01]);
    }
    #[test]
    fn formatted_lines_with_byte_count() {
        let lines: Vec<String> = [
            "013",
            "0:490201574442",
            "1:5A5A5A31323334",
            "2:353637383930",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let m = parse_messages(&lines, 3, true);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].data.len(), 19);
    }
    #[test]
    fn incomplete_multiframe_is_dropped() {
        let m = parse_messages(&["7E810144902014A31".into()], 3, true);
        assert!(m.is_empty());
    }
    #[test]
    fn legacy_frames_drop_header_and_checksum() {
        let m = parse_messages(&["486B104301330000AA".into()], 6, false);
        assert_eq!(m[0].data, vec![0x43, 0x01, 0x33, 0x00, 0x00]);
    }
    #[test]
    fn full_read_with_codes_vin_mil_freeze() {
        let mut e = elm(&[
            ("03", "7E8 06 43 02 01 33 C1 00\r\r>"),
            ("07", "7E8 04 47 01 03 00\r\r>"),
            ("0A", "NO DATA\r\r>"),
            ("0902", "7E8 10 14 49 02 01 56 46 31\r7E8 21 41 42 43 44 45 46 47\r7E8 22 31 32 33 34 35 36 37\r\r>"),
            ("020200", "7E8 05 42 02 00 01 33\r\r>"),
            ("020400", "7E8 04 42 04 00 80\r\r>"),
            ("020500", "7E8 04 42 05 00 7B\r\r>"),
            ("020C00", "7E8 05 42 0C 00 1A F8\r\r>"),
            ("020D00", "7E8 04 42 0D 00 41\r\r>"),
        ]);
        e.init().unwrap();
        let r = e.read_all().unwrap();
        assert_eq!(r.mil, Some(true));
        assert_eq!(r.protocol, "6");
        let codes: Vec<_> = r
            .dtcs
            .iter()
            .map(|d| format!("{}:{:?}", d.code, d.kind))
            .collect();
        assert_eq!(codes, vec!["P0133:Stored", "U0100:Stored", "P0300:Pending"]);
        assert_eq!(r.vin, "VF1ABCDEFG1234567");
        assert!(
            r.freeze.iter().any(|f| f.value == "P0133"),
            "{:?} {:?}",
            r.freeze,
            r.notes
        );
        assert!(r
            .freeze
            .iter()
            .any(|f| f.name == "Régime moteur" && f.value == "1726 tr/min"));
        assert!(r
            .freeze
            .iter()
            .any(|f| f.name.starts_with("Température liquide") && f.value == "83 °C"));
        assert!(r.freeze.iter().any(|f| f.value == "65 km/h"));
    }
    #[test]
    fn no_codes_and_no_data_are_not_errors() {
        let mut e = elm(&[
            ("03", "7E8 02 43 00\r\r>"),
            ("07", "NO DATA\r\r>"),
            ("0A", "NO DATA\r\r>"),
            ("0902", "NO DATA\r\r>"),
        ]);
        e.init().unwrap();
        let r = e.read_all().unwrap();
        assert!(r.dtcs.is_empty());
        assert_eq!(r.vin, "");
    }
    #[test]
    fn clone_that_echoes_and_splits_chunks() {
        let mut p = base();
        p.push(("03", "7E8 04 43 01 01 71\r\r>"));
        p.push(("07", "NO DATA\r\r>"));
        p.push(("0A", "?\r\r>"));
        p.push(("0902", "NO DATA\r\r>"));
        let mut emu = Emu::new(&p);
        emu.echo = true;
        emu.chunk = 3;
        let mut e = Elm::new(emu).with_timeout(Duration::from_millis(200));
        e.init().unwrap();
        let r = e.read_all().unwrap();
        assert_eq!(r.dtcs[0].code, "P0171");
        assert!(r.notes.iter().any(|n| n.starts_with("mode 0A")));
    }
    #[test]
    fn unknown_command_is_an_adapter_error() {
        let mut e = elm(&[]);
        e.init().unwrap();
        assert!(matches!(
            e.command("ZZ", Duration::from_millis(100)),
            Err(ObdError::Adapter(_))
        ));
    }
    #[test]
    fn unable_to_connect_and_dead_adapter() {
        let mut e = elm(&[("0101", "SEARCHING...\rUNABLE TO CONNECT\r\r>")]);
        e.init().unwrap();
        assert!(matches!(e.read_all(), Err(ObdError::NoVehicle(_))));
        let mut emu = Emu::new(&base());
        emu.dead = true;
        let mut e = Elm::new(emu)
            .with_timeout(Duration::from_millis(50))
            .with_speedup(100);
        assert!(e.init().is_err());
    }
    /// Cheap v1.5 clone: echoes everything, prints BUS INIT banners, fails the automatic search.
    fn clone15(extra_proto: &[(&str, &str, &str)]) -> Elm<Emu> {
        let mut p = base();
        p.retain(|(k, _)| *k != "0101" && *k != "ATDPN");
        p.extend_from_slice(&[
            ("ATSTFF", "OK\r\r>"),
            ("ATSP6", "OK\r\r>"),
            ("ATSP3", "OK\r\r>"),
            ("03", "NO DATA\r\r>"),
            ("07", "NO DATA\r\r>"),
            ("0A", "NO DATA\r\r>"),
            ("0902", "NO DATA\r\r>"),
        ]);
        let mut emu = Emu::new(&p);
        emu.echo = true;
        emu.chunk = 5;
        emu.proto_script.insert(
            ("0".into(), "0101".into()),
            "SEARCHING...\rBUS INIT: ...ERROR\rUNABLE TO CONNECT\r\r>".into(),
        );
        for (proto, cmd, ans) in extra_proto {
            emu.proto_script
                .insert((proto.to_string(), cmd.to_string()), ans.to_string());
        }
        Elm::new(emu)
            .with_timeout(Duration::from_millis(200))
            .with_speedup(50)
    }
    #[test]
    fn clone_falls_back_to_can_11_500() {
        let mut e = clone15(&[
            ("6", "0101", "7E8 06 41 01 00 07 E5 00\r\r>"),
            ("6", "ATDPN", "A6\r\r>"),
            ("6", "03", "7E8 04 43 01 03 00\r\r>"),
        ]);
        e.init().unwrap();
        let r = e.read_all().unwrap();
        assert_eq!(r.protocol, "6");
        assert_eq!(r.mil, Some(false));
        assert_eq!(r.dtcs[0].code, "P0300");
    }
    #[test]
    fn clone_falls_back_to_iso_9141() {
        let mut e = clone15(&[
            ("3", "0101", "BUS INIT: OK\r486B104101820700E5AA\r\r>"),
            ("3", "ATDPN", "A3\r\r>"),
            ("3", "03", "486B1043013300000000AA\r\r>"),
        ]);
        e.init().unwrap();
        let r = e.read_all().unwrap();
        assert_eq!(r.protocol, "3");
        assert_eq!(r.mil, Some(true));
        assert_eq!(r.dtcs[0].code, "P0133");
    }
    #[test]
    fn clone_with_no_working_protocol_reports_no_vehicle() {
        let mut e = clone15(&[]);
        e.init().unwrap();
        assert!(matches!(e.read_all(), Err(ObdError::NoVehicle(_))));
    }
    /// A port that never stops emitting (not an adapter): init must give up quickly.
    struct Chatty;
    impl Transport for Chatty {
        fn write_all(&mut self, _d: &[u8]) -> Result<(), ObdError> {
            Ok(())
        }
        fn read_chunk(&mut self, _t: Duration) -> Result<Vec<u8>, ObdError> {
            Ok(vec![b'x'; 64])
        }
    }
    #[test]
    fn endless_stream_is_not_an_elm() {
        let t0 = Instant::now();
        let mut e = Elm::new(Chatty);
        assert_eq!(e.init(), Err(ObdError::NotElm));
        assert!(t0.elapsed() < Duration::from_secs(3));
    }
    #[test]
    fn clear_is_sent_only_once_even_on_timeout() {
        let mut e = elm(&[("04", "")]);
        e.init().unwrap();
        e.request("0101").unwrap();
        e.t.queue.clear();
        e.t.script.insert("04".into(), String::new());
        // 04 was written, the answer never came: reported as sent but unconfirmed.
        assert!(!e.clear().unwrap().confirmed);
        assert_eq!(e.t.sent.iter().filter(|c| *c == "04").count(), 1);
    }
    #[test]
    fn clear_never_leaves_04_last_nor_sends_a_bare_cr() {
        let mut e = elm(&[("04", "7E8 01 44\r\r>")]);
        e.init().unwrap();
        e.clear().unwrap();
        // A new session on the same adapter.
        e.init().unwrap();
        let sent = &e.t.sent;
        assert!(sent.iter().all(|c| !c.is_empty()), "bare CR sent: {sent:?}");
        let i = sent.iter().position(|c| c == "04").unwrap();
        assert!(
            sent[..i].iter().any(|c| c == "0101"),
            "protocol established before 04"
        );
        assert_eq!(sent[i + 1], "0101", "neutral command after 04");
        assert_eq!(sent.iter().filter(|c| *c == "04").count(), 1);
    }
    #[test]
    fn clear_with_unable_to_connect_sends_04_at_most_once_without_fallback() {
        let mut e = clone15(&[]);
        e.init().unwrap();
        // The protocol could not be established: 04 was never sent, so this is a plain error (no journal entry).
        assert!(e.clear().is_err());
        assert!(!e.t.sent.iter().any(|c| c == "04"));
        let mut e = elm(&[("04", "SEARCHING...\rUNABLE TO CONNECT\r\r>")]);
        e.init().unwrap();
        assert!(!e.clear().unwrap().confirmed);
        assert_eq!(e.t.sent.iter().filter(|c| *c == "04").count(), 1);
        assert!(!e.t.sent.iter().any(|c| c == "ATSP6" || c == "ATSP3"));
    }
    #[test]
    fn non_elm_device_is_rejected() {
        let mut e = Elm::new(Emu::new(&[
            ("", "\r>"),
            ("ATZ", "HELLO\r>"),
            ("ATI", "HELLO\r>"),
        ]));
        assert_eq!(e.init(), Err(ObdError::NotElm));
    }
    #[test]
    fn clear_requires_confirmation() {
        let mut e = elm(&[("04", "7E8 01 44\r\r>")]);
        e.init().unwrap();
        e.request("0101").unwrap();
        assert!(e.clear().unwrap().confirmed);
        let mut e = elm(&[("04", "NO DATA\r\r>")]);
        e.init().unwrap();
        let o = e.clear().unwrap();
        assert!(!o.confirmed && !o.reason.is_empty());
    }
}
