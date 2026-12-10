//! System-wide audio routing. Apps play into a virtual device, Power EQ reads it, runs the
//! processor and plays the result on the real output.
//!   Linux:   a PipeWire/PulseAudio null sink "Power EQ" made the default; parec -> EQ -> pacat.
//!   Windows: VB-Audio Virtual Cable ("CABLE Input" set as the default playback device by the user).

use crate::engine::{Params, Processor};
use std::sync::{Arc, Mutex};

pub struct Shared {
    pub params: Mutex<Arc<Params>>,
    /// Set by the audio side when something goes wrong after start.
    pub error: Mutex<Option<String>>,
    /// When the last buffer underrun/overrun happened: a glitch, not a failure (audio keeps
    /// playing), so it's shown only for a few seconds instead of staying as an error.
    pub glitch_at: Mutex<Option<std::time::Instant>>,
}

impl Shared {
    pub fn new(params: Arc<Params>) -> Self {
        Shared { params: Mutex::new(params), error: Mutex::new(None), glitch_at: Mutex::new(None) }
    }
    /// True while a glitch happened within `secs` seconds.
    pub fn glitched_within(&self, secs: u64) -> bool {
        self.glitch_at.lock().unwrap().is_some_and(|t| t.elapsed().as_secs() < secs)
    }
    fn latest(&self, proc: &mut Processor) {
        let p = self.params.lock().unwrap().clone();
        if !Arc::ptr_eq(&p, proc.params()) { proc.set(p); }
    }
    fn fail(&self, e: impl ToString) { *self.error.lock().unwrap() = Some(e.to_string()); }
}

pub use imp::{inputs, outputs, start, Backend};

/// A device: (id, label).
pub type Output = (String, String);

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::io::{Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};

    const SINK: &str = "power_eq";
    const RATE: u32 = 48000; // keep in step with FMT

    fn pactl(args: &[&str]) -> Result<String, String> {
        let o = Command::new("pactl").env("LC_ALL", "C").args(args).output().map_err(|e| format!("pactl not found ({e}); install pipewire-pulse or pulseaudio-utils"))?;
        if !o.status.success() { return Err(format!("pactl {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim())); }
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    pub struct Backend {
        pub rate: f64,
        /// Output device id (sink name) the EQ plays to.
        pub target: String,
        /// Input device id; empty: Linux always records Power EQ's own sink.
        pub source: String,
        module: String,
        stop: Arc<AtomicBool>,
        rec: Child,
        play: Arc<Mutex<Child>>,
        watchdog: Option<Child>,
        shared: Arc<Shared>,
    }

    /// Real sinks with their descriptions, Power EQ's own left out.
    pub fn outputs() -> Vec<Output> {
        let text = pactl(&["list", "sinks"]).unwrap_or_default();
        let mut out = Vec::new();
        let mut name = None;
        for l in text.lines().map(str::trim) {
            if let Some(n) = l.strip_prefix("Name: ") { name = Some(n.to_string()); }
            if let (Some(d), Some(n)) = (l.strip_prefix("Description: "), &name) {
                if n != SINK { out.push((n.clone(), d.to_string())); }
                name = None;
            }
        }
        out
    }

    /// Linux records Power EQ's own sink, so there's no input to choose.
    pub fn inputs() -> Vec<Output> { Vec::new() }

    fn spawn_play(target: &str) -> Result<Child, String> {
        Command::new("pacat").args(["--playback", "-d", target, "--latency-msec=30", "--client-name=Power EQ"]).args(FMT)
            .stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(|e| format!("pacat: {e}"))
    }

    const FMT: [&str; 4] = ["--format=float32le", "--rate=48000", "--channels=2", "--raw"];

    pub fn start(shared: Arc<Shared>, output: Option<String>, _input: Option<String>) -> Result<Backend, String> {
        // A previous run that was killed may have left its sink behind.
        for line in pactl(&["list", "short", "modules"])?.lines() {
            if line.contains(&format!("sink_name={SINK}")) {
                if let Some(id) = line.split_whitespace().next() { let _ = pactl(&["unload-module", id]); }
            }
        }
        let sinks: Vec<String> = outputs().into_iter().map(|o| o.0).collect();
        let default = pactl(&["get-default-sink"]).unwrap_or_default();
        let target = match output {
            Some(o) => sinks.iter().find(|s| s.contains(&o)).cloned().ok_or(format!("no output device matching \"{o}\"; available: {}", sinks.join(", ")))?,
            None => if sinks.contains(&default) { default.clone() } else { sinks.first().cloned().ok_or("no output device found")? },
        };
        let module = pactl(&["load-module", "module-null-sink", &format!("sink_name={SINK}"), "sink_properties=device.description=\"Power EQ\""])?;
        let mut rec = Command::new("parec").args(["-d", &format!("{SINK}.monitor"), "--latency-msec=20", "--client-name=Power EQ"]).args(FMT)
            .stdout(Stdio::piped()).stdin(Stdio::null()).spawn().map_err(|e| format!("parec: {e}"))?;
        let play = Arc::new(Mutex::new(spawn_play(&target)?));
        let mut src = rec.stdout.take().unwrap();
        let mut b = Backend {
            rate: RATE as f64, target, source: String::new(), module, stop: Arc::new(AtomicBool::new(false)),
            rec, play: play.clone(), watchdog: None, shared: shared.clone(),
        };
        pactl(&["set-default-sink", SINK])?;
        b.arm_watchdog();

        let stop = b.stop.clone();
        std::thread::spawn(move || {
            const FRAMES: usize = 256;
            let mut bytes = vec![0u8; FRAMES * 8];
            let mut buf = vec![0f32; FRAMES * 2];
            let mut proc = Processor::new(shared.params.lock().unwrap().clone());
            while !stop.load(Ordering::Relaxed) {
                if let Err(e) = src.read_exact(&mut bytes) { if !stop.load(Ordering::Relaxed) { shared.fail(format!("audio input stopped: {e}")); } return; }
                for (v, c) in buf.iter_mut().zip(bytes.chunks_exact(4)) { *v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]); }
                shared.latest(&mut proc);
                proc.process(&mut buf);
                for (c, v) in bytes.chunks_exact_mut(4).zip(&buf) { c.copy_from_slice(&v.to_le_bytes()); }
                // The player is swapped when the output changes; a failed write just drops this block.
                let mut p = play.lock().unwrap();
                if let Some(w) = p.stdin.as_mut() {
                    if let Err(e) = w.write_all(&bytes) { if !stop.load(Ordering::Relaxed) { shared.fail(format!("audio output stopped: {e}")); } }
                }
            }
        });
        Ok(b)
    }

    impl Backend {
        /// If this process dies without cleaning up, put the output back as default so sound doesn't go silent.
        fn arm_watchdog(&mut self) {
            if let Some(w) = &mut self.watchdog { let _ = w.kill(); let _ = w.wait(); }
            self.watchdog = Command::new("setsid").args(["sh", "-c", &format!(
                "while kill -0 {} 2>/dev/null; do sleep 1; done; pactl set-default-sink '{}'; pactl unload-module {}",
                std::process::id(), self.target.replace('\'', ""), self.module,
            )]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
        }

        /// Play to another output; apps keep playing into Power EQ.
        pub fn set_output(&mut self, id: &str) -> Result<(), String> {
            if id == self.target { return Ok(()); }
            let new = spawn_play(id)?;
            let mut old = std::mem::replace(&mut *self.play.lock().unwrap(), new);
            let _ = old.kill(); let _ = old.wait();
            self.target = id.to_string();
            *self.shared.error.lock().unwrap() = None;
            self.arm_watchdog();
            Ok(())
        }

        pub fn set_input(&mut self, _id: &str) -> Result<(), String> { Err("the input can't be changed on Linux".into()) }

        /// Called about once a second: when someone picks another default output (e.g. in the
        /// desktop's sound menu), play there instead and make Power EQ the default again.
        /// Also moves off an output that disappeared. Returns the new output when it changed.
        pub fn poll(&mut self) -> Option<String> {
            let def = pactl(&["get-default-sink"]).ok()?;
            let outs = outputs();
            let next = if def != SINK && outs.iter().any(|o| o.0 == def) {
                let _ = pactl(&["set-default-sink", SINK]);
                def
            } else if !outs.iter().any(|o| o.0 == self.target) {
                outs.first()?.0.clone()
            } else {
                return None;
            };
            if next == self.target { return None; }
            self.set_output(&next).ok().map(|_| next)
        }
    }

    impl Drop for Backend {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.rec.kill(); let _ = self.rec.wait();
            { let mut p = self.play.lock().unwrap(); let _ = p.kill(); let _ = p.wait(); }
            let _ = pactl(&["set-default-sink", &self.target]);
            let _ = pactl(&["unload-module", &self.module]);
            if let Some(w) = &mut self.watchdog { let _ = w.kill(); let _ = w.wait(); }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::SampleFormat;
    use std::collections::VecDeque;

    pub struct Backend {
        pub rate: f64,
        /// Output device name the EQ plays to.
        pub target: String,
        /// Input device name the EQ listens to.
        pub source: String,
        input: cpal::Stream,
        output: cpal::Stream,
        ring: Arc<Mutex<VecDeque<f32>>>,
        shared: Arc<Shared>,
    }

    fn name(d: &cpal::Device) -> String { d.description().map(|x| x.name().to_string()).unwrap_or_default() }

    /// Stream error callback: an xrun (WASAPI's data discontinuity) is a passing glitch;
    /// anything else stops the stream and stays shown.
    fn report(s: &Shared, err: cpal::Error) {
        if matches!(err.kind(), cpal::ErrorKind::Xrun) { *s.glitch_at.lock().unwrap() = Some(std::time::Instant::now()); } else { s.fail(err); }
    }

    /// VB-Cable's endpoints. A second cable's playback side can be named
    /// "Speakers (2- VB-Audio Virtual Cable)", so match the driver name, not only "CABLE".
    fn is_cable(n: &str) -> bool { n.contains("CABLE") || n.contains("VB-Audio") }

    /// Output devices other than VB-Cable.
    pub fn outputs() -> Vec<Output> {
        let Ok(devs) = cpal::default_host().output_devices() else { return Vec::new() };
        devs.map(|d| name(&d)).filter(|n| !is_cable(n)).map(|n| (n.clone(), n)).collect()
    }

    /// Capture devices Power EQ can listen to, VB-Cable's outputs first.
    pub fn inputs() -> Vec<Output> {
        let Ok(devs) = cpal::default_host().input_devices() else { return Vec::new() };
        let mut v: Vec<String> = devs.map(|d| name(&d)).collect();
        v.sort_by_key(|n| !n.contains("CABLE Output"));
        v.into_iter().map(|n| (n.clone(), n)).collect()
    }

    /// "(2- VB-Audio Virtual Cable)": what a cable's playback and capture sides share in their names.
    fn suffix(n: &str) -> &str { n.find('(').map_or("", |i| &n[i..]) }

    /// The CABLE Output paired with the default playback device when that is a cable
    /// (there can be more than one cable), else the first CABLE Output.
    fn default_input(host: &cpal::Host) -> Option<cpal::Device> {
        let ins: Vec<cpal::Device> = host.input_devices().ok()?.filter(|d| name(d).contains("CABLE Output")).collect();
        let def = host.default_output_device().map(|d| name(&d)).filter(|n| is_cable(n));
        let i = def.and_then(|n| ins.iter().position(|d| suffix(&name(d)) == suffix(&n))).unwrap_or(0);
        ins.into_iter().nth(i)
    }

    /// Input stream: reads `dev`, runs the processor and fills the ring (stereo). Returns it with its rate.
    fn record(dev: &cpal::Device, ring: Arc<Mutex<VecDeque<f32>>>, shared: &Arc<Shared>) -> Result<(cpal::Stream, f64), String> {
        let e = |e: cpal::Error| e.to_string();
        let ic = dev.default_input_config().map_err(e)?;
        if ic.sample_format() != SampleFormat::F32 { return Err("devices must use 32-bit float (WASAPI shared mode)".into()); }
        let rate = ic.sample_rate() as f64;
        let icn = ic.channels() as usize;
        let max = (rate * 0.2) as usize * 2;
        let s = shared.clone();
        let mut proc = Processor::new(shared.params.lock().unwrap().clone());
        let mut buf = Vec::new();
        let ins = dev.build_input_stream::<f32, _, _>(ic.config(), move |data, _| {
            buf.clear();
            for fr in data.chunks(icn) { buf.push(fr[0]); buf.push(*fr.get(1).unwrap_or(&fr[0])); }
            s.latest(&mut proc);
            proc.process(&mut buf);
            let mut q = ring.lock().unwrap();
            q.extend(&buf);
            // The two devices run on separate clocks: drop the oldest audio rather than drift behind.
            while q.len() > max { q.pop_front(); }
        }, { let s = shared.clone(); move |err| report(&s, err) }, None).map_err(e)?;
        ins.play().map_err(e)?;
        Ok((ins, rate))
    }

    /// Output stream draining the ring (stereo) into `dev`; checks it runs at `rate`.
    fn play(dev: &cpal::Device, rate: f64, ring: Arc<Mutex<VecDeque<f32>>>, shared: &Arc<Shared>) -> Result<cpal::Stream, String> {
        let e = |e: cpal::Error| e.to_string();
        let oc = dev.default_output_config().map_err(e)?;
        if oc.sample_format() != SampleFormat::F32 { return Err("devices must use 32-bit float (WASAPI shared mode)".into()); }
        if oc.sample_rate() as f64 != rate {
            return Err(format!("the input runs at {rate} Hz and {} at {} Hz: set both to the same rate in Sound settings", name(dev), oc.sample_rate()));
        }
        let ocn = oc.channels() as usize;
        let s = shared.clone();
        let st = dev.build_output_stream::<f32, _, _>(oc.config(), move |data, _| {
            let mut q = ring.lock().unwrap();
            for fr in data.chunks_mut(ocn) {
                let (l, r) = if q.len() >= 2 { (q.pop_front().unwrap(), q.pop_front().unwrap()) } else { (0.0, 0.0) };
                fr.fill(0.0);
                fr[0] = l;
                if ocn > 1 { fr[1] = r; }
            }
        }, move |err| report(&s, err), None).map_err(e)?;
        st.play().map_err(e)?;
        Ok(st)
    }

    impl Backend {
        pub fn set_output(&mut self, id: &str) -> Result<(), String> {
            let dev = cpal::default_host().output_devices().map_err(|e| e.to_string())?.find(|d| name(d) == id).ok_or(format!("{id} not found"))?;
            self.output = play(&dev, self.rate, self.ring.clone(), &self.shared)?;
            self.target = id.to_string();
            *self.shared.error.lock().unwrap() = None;
            Ok(())
        }

        /// Listen to another capture device. The output is reopened when the rates differ,
        /// and must accept the new rate.
        pub fn set_input(&mut self, id: &str) -> Result<(), String> {
            let host = cpal::default_host();
            let dev = host.input_devices().map_err(|e| e.to_string())?.find(|d| name(d) == id).ok_or(format!("{id} not found"))?;
            let rate = dev.default_input_config().map_err(|e| e.to_string())?.sample_rate() as f64;
            if rate != self.rate {
                let out = host.output_devices().map_err(|e| e.to_string())?.find(|d| name(d) == self.target).ok_or(format!("{} not found", self.target))?;
                self.output = play(&out, rate, self.ring.clone(), &self.shared)?;
                self.rate = rate;
            }
            self.ring.lock().unwrap().clear();
            self.input = record(&dev, self.ring.clone(), &self.shared)?.0;
            self.source = id.to_string();
            *self.shared.error.lock().unwrap() = None;
            Ok(())
        }

        /// Windows apps follow the default device (CABLE Input), so there's nothing to follow here.
        pub fn poll(&mut self) -> Option<String> { None }
    }

    /// `input`: a saved or --input device name; when no device matches, the cable is used.
    pub fn start(shared: Arc<Shared>, output: Option<String>, input: Option<String>) -> Result<Backend, String> {
        let host = cpal::default_host();
        let e = |e: cpal::Error| e.to_string();
        let chosen = input.and_then(|i| host.input_devices().ok()?.find(|d| name(d).contains(i.as_str())));
        let input = chosen.or_else(|| default_input(&host))
            .ok_or("VB-Audio Virtual Cable not found. Install it, then set \"CABLE Input\" as the default playback device.")?;
        let outs: Vec<cpal::Device> = host.output_devices().map_err(e)?.collect();
        let out = match &output {
            Some(o) => outs.into_iter().find(|d| name(d).contains(o.as_str())),
            None => host.default_output_device().filter(|d| !is_cable(&name(d))).or_else(|| outs.into_iter().find(|d| !is_cable(&name(d)))),
        }.ok_or("no output device found (use --output <name>)")?;
        let ring = Arc::new(Mutex::new(VecDeque::<f32>::new()));
        let (ins, rate) = record(&input, ring.clone(), &shared)?;
        let output = play(&out, rate, ring.clone(), &shared)?;
        Ok(Backend { rate, target: name(&out), source: name(&input), input: ins, output, ring, shared })
    }
}
