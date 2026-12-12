//! Transports (serial, Wi-Fi TCP, BLE) and Tauri commands for ELM327 adapters.
use crate::elm327::{ClearOutcome, Elm, ObdError, Reading, Transport};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    sync::mpsc,
    time::Duration,
};
use tauri::State;

pub struct ObdBusy(pub std::sync::atomic::AtomicBool);
struct BusyGuard<'a>(&'a std::sync::atomic::AtomicBool);
impl<'a> BusyGuard<'a> {
    fn take(b: &'a ObdBusy) -> Result<Self, String> {
        if b.0.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err("Une communication avec un adaptateur est déjà en cours.".into());
        }
        Ok(BusyGuard(&b.0))
    }
}
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Conn {
    Serial { port: String },
    Tcp { host: String, port: u16 },
    Ble { id: String },
}

#[derive(Serialize)]
pub struct PortInfo {
    pub port: String,
    pub label: String,
}
#[derive(Serialize, Clone)]
pub struct BleInfo {
    pub id: String,
    pub name: String,
}

// ---------- serial ----------
struct SerialTransport(Box<dyn serialport::SerialPort>);
impl Transport for SerialTransport {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
        self.0
            .write_all(data)
            .and_then(|_| self.0.flush())
            .map_err(|e| ObdError::Io(e.to_string()))
    }
    fn read_chunk(&mut self, timeout: Duration) -> Result<Vec<u8>, ObdError> {
        self.0
            .set_timeout(timeout.max(Duration::from_millis(1)))
            .map_err(|e| ObdError::Io(e.to_string()))?;
        let mut buf = [0u8; 512];
        match self.0.read(&mut buf) {
            Ok(n) => Ok(buf[..n].to_vec()),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(vec![]),
            Err(e) => Err(ObdError::Io(e.to_string())),
        }
    }
}

// ---------- TCP (Wi-Fi adapters) ----------
struct TcpTransport(TcpStream);
impl Transport for TcpTransport {
    fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
        self.0
            .write_all(data)
            .map_err(|e| ObdError::Io(e.to_string()))
    }
    fn read_chunk(&mut self, timeout: Duration) -> Result<Vec<u8>, ObdError> {
        self.0
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))
            .map_err(|e| ObdError::Io(e.to_string()))?;
        let mut buf = [0u8; 512];
        match self.0.read(&mut buf) {
            Ok(0) => Err(ObdError::Io("connexion fermée".into())),
            Ok(n) => Ok(buf[..n].to_vec()),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(vec![])
            }
            Err(e) => Err(ObdError::Io(e.to_string())),
        }
    }
}

/// Wi-Fi adapters live on the local network: refuse anything that is not a private or link-local address (loopback is refused too).
pub fn parse_local_addr(host: &str, port: u16) -> Result<SocketAddr, String> {
    let ip: IpAddr = host
        .trim()
        .parse()
        .map_err(|_| "Adresse IP invalide (ex. 192.168.0.10).".to_string())?;
    let local = match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || (cfg!(test) && v.is_loopback()),
        IpAddr::V6(v) => {
            (cfg!(test) && v.is_loopback())
                || (v.segments()[0] & 0xffc0) == 0xfe80
                || (v.segments()[0] & 0xfe00) == 0xfc00
        }
    };
    if !local {
        return Err("Seules les adresses du réseau local sont autorisées.".into());
    }
    if port == 0 {
        return Err("Port invalide.".into());
    }
    Ok(SocketAddr::new(ip, port))
}

// ---------- BLE ----------
mod ble {
    use super::*;
    use btleplug::api::{
        Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter,
        WriteType,
    };
    use btleplug::platform::{Manager, Peripheral};
    use futures::StreamExt;
    use tauri::async_runtime::block_on;
    use uuid::Uuid;

    fn short(u: u16) -> Uuid {
        Uuid::from_u128(((u as u128) << 96) | 0x0000_1000_8000_0080_5F9B_34FB)
    }
    /// Common ELM327 BLE services: FFF0 (Vgate, Veepeak...), FFE0 (clones), 18F0 (OBDLink CX / iCar).
    fn known_services() -> [Uuid; 3] {
        [short(0xFFF0), short(0xFFE0), short(0x18F0)]
    }
    fn err<E: std::fmt::Display>(e: E) -> ObdError {
        ObdError::Io(format!("Bluetooth : {e}"))
    }
    /// One adapter shared by scan and connect: btleplug only lists peripherals discovered by THIS adapter object.
    static ADAPTER: tokio::sync::Mutex<Option<btleplug::platform::Adapter>> =
        tokio::sync::Mutex::const_new(None);
    async fn adapter() -> Result<btleplug::platform::Adapter, ObdError> {
        let mut g = ADAPTER.lock().await;
        if let Some(a) = g.as_ref() {
            return Ok(a.clone());
        }
        let m = within(10, Manager::new()).await?;
        let a = within(10, m.adapters())
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| ObdError::Io("aucun adaptateur Bluetooth".into()))?;
        *g = Some(a.clone());
        Ok(a)
    }
    /// Every Bluetooth await is bounded: a stuck stack must not freeze the app nor keep the busy flag.
    async fn within<T, E: std::fmt::Display>(
        secs: u64,
        f: impl std::future::Future<Output = Result<T, E>>,
    ) -> Result<T, ObdError> {
        match tokio::time::timeout(Duration::from_secs(secs), f).await {
            Ok(r) => r.map_err(err),
            Err(_) => Err(ObdError::Timeout),
        }
    }
    pub fn scan(seconds: u64) -> Result<Vec<BleInfo>, ObdError> {
        block_on(async {
            let a = adapter().await?;
            within(10, a.start_scan(ScanFilter::default())).await?;
            tokio::time::sleep(Duration::from_secs(seconds.clamp(2, 15))).await;
            let _ = within(5, a.stop_scan()).await;
            let mut out = vec![];
            for p in within(10, a.peripherals()).await? {
                if let Ok(Ok(Some(props))) =
                    tokio::time::timeout(Duration::from_secs(3), p.properties()).await
                {
                    let name = props.local_name.unwrap_or_default();
                    let known = props.services.iter().any(|s| known_services().contains(s));
                    if known || !name.is_empty() {
                        out.push(BleInfo {
                            id: p.id().to_string(),
                            name: if name.is_empty() {
                                "(sans nom)".into()
                            } else {
                                name
                            },
                        });
                    }
                }
            }
            out.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(out)
        })
    }
    pub struct BleTransport {
        p: Peripheral,
        write: Characteristic,
        rx: mpsc::Receiver<Vec<u8>>,
        task: tauri::async_runtime::JoinHandle<()>,
    }
    pub fn connect(id: &str) -> Result<BleTransport, ObdError> {
        block_on(async {
            let a = adapter().await?;
            let find = |list: Vec<Peripheral>| list.into_iter().find(|p| p.id().to_string() == id);
            let mut found = find(within(10, a.peripherals()).await?);
            if found.is_none() {
                // Not seen by the shared adapter yet (e.g. app restarted): short scan until the id shows up.
                within(10, a.start_scan(ScanFilter::default())).await?;
                for _ in 0..16 {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    found = find(within(10, a.peripherals()).await?);
                    if found.is_some() {
                        break;
                    }
                }
                let _ = within(5, a.stop_scan()).await;
            }
            let p = found.ok_or_else(|| {
                ObdError::Io("appareil Bluetooth introuvable (relancez la recherche)".into())
            })?;
            if !matches!(within(5, p.is_connected()).await, Ok(true)) {
                within(15, p.connect()).await?;
            }
            within(15, p.discover_services()).await?;
            let known = known_services();
            let mut notify = None;
            let mut write = None;
            for s in p.services().into_iter().filter(|s| known.contains(&s.uuid)) {
                for c in &s.characteristics {
                    if notify.is_none()
                        && c.properties
                            .intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE)
                    {
                        notify = Some(c.clone());
                    }
                    if c.properties
                        .intersects(CharPropFlags::WRITE_WITHOUT_RESPONSE | CharPropFlags::WRITE)
                        && (write.is_none()
                            || c.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE))
                    {
                        write = Some(c.clone());
                    }
                }
                if notify.is_some() && write.is_some() {
                    break;
                }
            }
            let (Some(n), Some(w)) = (notify, write) else {
                let _ = p.disconnect().await;
                return Err(ObdError::Io(
                    "services ELM327 (FFF0/FFE0/18F0) introuvables sur cet appareil".into(),
                ));
            };
            within(10, p.subscribe(&n)).await?;
            let mut stream = within(10, p.notifications()).await?;
            let (tx, rx) = mpsc::channel();
            let task = tauri::async_runtime::spawn(async move {
                while let Some(v) = stream.next().await {
                    if tx.send(v.value).is_err() {
                        break;
                    }
                }
            });
            Ok(BleTransport {
                p,
                write: w,
                rx,
                task,
            })
        })
    }
    impl Transport for BleTransport {
        fn write_all(&mut self, data: &[u8]) -> Result<(), ObdError> {
            let kind = if self
                .write
                .properties
                .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
            {
                WriteType::WithoutResponse
            } else {
                WriteType::WithResponse
            };
            for c in data.chunks(20) {
                block_on(within(5, self.p.write(&self.write, c, kind)))?;
            }
            Ok(())
        }
        fn read_chunk(&mut self, timeout: Duration) -> Result<Vec<u8>, ObdError> {
            match self.rx.recv_timeout(timeout) {
                Ok(v) => Ok(v),
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(vec![]),
                Err(_) => Err(ObdError::Io("connexion Bluetooth perdue".into())),
            }
        }
    }
    impl Drop for BleTransport {
        fn drop(&mut self) {
            self.task.abort();
            let _ = block_on(within(3, self.p.disconnect()));
        }
    }
}

enum Op {
    Read,
    Clear,
}
enum Out {
    Read(Box<Reading>),
    Cleared(ClearOutcome),
}
fn exec<T: Transport>(mut e: Elm<T>, op: &Op) -> Result<Out, ObdError> {
    match op {
        Op::Read => e.read_all().map(|r| Out::Read(Box::new(r))),
        Op::Clear => e.clear().map(Out::Cleared),
    }
}
fn run_op<T: Transport>(t: T, op: &Op) -> Result<Out, ObdError> {
    let mut e = Elm::new(t);
    e.init()?;
    exec(e, op)
}
fn run(conn: Conn, op: Op) -> Result<Out, String> {
    match conn {
        Conn::Serial { port } => {
            let known = serialport::available_ports().map_err(|e| e.to_string())?;
            if !known.iter().any(|p| p.port_name == port) {
                return Err("Port série inconnu : actualisez la liste.".into());
            }
            let mut last = ObdError::NotElm;
            for baud in [38400u32, 115200, 9600] {
                let sp = serialport::new(&port, baud)
                    .timeout(Duration::from_millis(500))
                    .open()
                    .map_err(|e| format!("Ouverture du port impossible : {e}"))?;
                let mut e = Elm::new(SerialTransport(sp));
                // Only a failed init means "wrong baud rate": errors during read/clear are reported as they are.
                match e.init() {
                    Ok(()) => return exec(e, &op).map_err(|e| e.to_string()),
                    // Keep the real reason (silence vs. wrong device) instead of a generic message.
                    Err(e @ (ObdError::NotElm | ObdError::Timeout)) => last = e,
                    Err(other) => return Err(other.to_string()),
                }
            }
            Err(last.to_string())
        }
        Conn::Tcp { host, port } => {
            let addr = parse_local_addr(&host, port)?;
            let s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|_| {
                "Connexion Wi-Fi impossible : êtes-vous connecté au réseau de l'adaptateur ?"
                    .to_string()
            })?;
            let _ = s.set_nodelay(true);
            run_op(TcpTransport(s), &op).map_err(|e| e.to_string())
        }
        Conn::Ble { id } => {
            let t = ble::connect(&id).map_err(|e| e.to_string())?;
            run_op(t, &op).map_err(|e| e.to_string())
        }
    }
}

/// Ports that look like an OBD adapter (paired Bluetooth SPP appears as COMx / /dev/cu.<name>).
pub fn is_preferred(name: &str, product: &str, bluetooth: bool) -> bool {
    let hay = format!("{name} {product}").to_lowercase();
    bluetooth
        || [
            "obd", "elm", "p02", "ediag", "vgate", "veepeak", "konnwei", "bafx", "icar",
        ]
        .iter()
        .any(|k| hay.contains(k))
}
#[tauri::command]
pub async fn obd_list_serial() -> Result<Vec<PortInfo>, String> {
    let ports = serialport::available_ports().map_err(|e| e.to_string())?;
    let mut out: Vec<(bool, PortInfo)> = ports
        .into_iter()
        // macOS lists each device twice (cu.* / tty.*): keep the callout device only.
        .filter(|p| !p.port_name.contains("/tty.") || cfg!(not(target_os = "macos")))
        .map(|p| {
            let (product, bt) = match &p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    (u.product.clone().unwrap_or_default(), false)
                }
                serialport::SerialPortType::BluetoothPort => (String::new(), true),
                _ => (String::new(), false),
            };
            let pref = is_preferred(&p.port_name, &product, bt);
            let kind = if bt {
                " (Bluetooth)".to_string()
            } else if product.is_empty() {
                String::new()
            } else {
                format!(" (USB {product})")
            };
            (
                pref,
                PortInfo {
                    label: format!(
                        "{}{}{}",
                        if pref { "\u{2605} " } else { "" },
                        p.port_name,
                        kind
                    ),
                    port: p.port_name,
                },
            )
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.port.cmp(&b.1.port)));
    Ok(out.into_iter().map(|x| x.1).collect())
}
#[tauri::command]
pub async fn obd_scan_ble(
    busy: State<'_, ObdBusy>,
    seconds: Option<u64>,
) -> Result<Vec<BleInfo>, String> {
    let _g = BusyGuard::take(&busy)?;
    tauri::async_runtime::spawn_blocking(move || {
        ble::scan(seconds.unwrap_or(6)).map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Recherche interrompue.".to_string())?
}
#[tauri::command]
pub async fn obd_read(busy: State<'_, ObdBusy>, conn: Conn) -> Result<Reading, String> {
    let _g = BusyGuard::take(&busy)?;
    match tauri::async_runtime::spawn_blocking(move || run(conn, Op::Read))
        .await
        .map_err(|_| "Lecture interrompue.".to_string())??
    {
        Out::Read(r) => Ok(*r),
        Out::Cleared(_) => Err("Réponse inattendue.".into()),
    }
}
#[tauri::command]
pub async fn obd_clear(busy: State<'_, ObdBusy>, conn: Conn) -> Result<ClearOutcome, String> {
    let _g = BusyGuard::take(&busy)?;
    match tauri::async_runtime::spawn_blocking(move || run(conn, Op::Clear))
        .await
        .map_err(|_| "Effacement interrompu.".to_string())??
    {
        Out::Cleared(o) => Ok(o),
        Out::Read(_) => Err("Réponse inattendue.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adapter_like_ports_are_highlighted() {
        assert!(is_preferred("/dev/cu.OBDII", "", false));
        assert!(is_preferred("/dev/cu.Ediag-P02", "", false));
        assert!(is_preferred("COM7", "", true));
        assert!(!is_preferred("/dev/cu.Bluetooth-Incoming-Port", "", false));
        assert!(!is_preferred("COM1", "", false));
    }
    #[test]
    fn only_local_addresses() {
        assert!(parse_local_addr("192.168.0.10", 35000).is_ok());
        assert!(parse_local_addr("10.1.2.3", 35000).is_ok());
        assert!(parse_local_addr("169.254.1.1", 35000).is_ok());
        assert!(parse_local_addr("8.8.8.8", 35000).is_err());
        assert!(parse_local_addr("example.com", 35000).is_err());
        assert!(parse_local_addr("192.168.0.10", 0).is_err());
        assert!(parse_local_addr("fe80::1", 35000).is_ok());
        assert!(parse_local_addr("2001:db8::1", 35000).is_err());
    }
}
