//! Runs the bridge over a USB link: frames from the PSP go into the bridge, and
//! the bridge's frames go back over USB. Used by the app and the stream test.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result};
use pspconnect_link::bridge::{Bridge, Event, Resolver, Stats, Tap};
use pspconnect_link::frame;

use crate::usb::UsbLink;

pub struct Relay {
    events: Sender<Event>,
    out: Option<Sender<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    link_down: Arc<AtomicBool>,
    stats: Arc<Mutex<Stats>>,
    bridge: Option<JoinHandle<()>>,
    io: Vec<JoinHandle<()>>,
}

fn bridge_frame(up: bool) -> Vec<u8> {
    let mut b = Vec::new();
    frame::encode_into(&mut b, frame::FRAME_BRIDGE, 0, &[up as u8]).expect("small frame");
    b
}

impl Relay {
    /// Starts relaying and tells the PSP (FRAME_BRIDGE) that it may open connections.
    /// Do the HELLO first: the link's request/reply calls are not available after this.
    /// `tap` reads along with the PSP's connections (the app shows the lobby's chat).
    pub fn start(link: UsbLink, resolve: Resolver, tap: Option<Tap>) -> Result<Relay> {
        let (mut reader, mut writer) = link.split();
        let (etx, erx) = mpsc::channel::<Event>();
        let (otx, orx) = mpsc::channel::<Vec<u8>>();
        let stop = Arc::new(AtomicBool::new(false));
        let link_down = Arc::new(AtomicBool::new(false));
        let mut io = Vec::new();

        {
            let (etx, link_down) = (etx.clone(), link_down.clone());
            io.push(thread::spawn(move || {
                for bytes in orx {
                    if writer.send_raw(bytes).is_err() {
                        link_down.store(true, Ordering::Relaxed);
                        let _ = etx.send(Event::LinkDown);
                        break;
                    }
                }
            }));
        }
        {
            let (etx, link_down, stop) = (etx.clone(), link_down.clone(), stop.clone());
            io.push(thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match reader.recv(Duration::from_millis(200)) {
                        Ok(Some(f)) => {
                            if etx.send(Event::Frame(f)).is_err() {
                                break;
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            link_down.store(true, Ordering::Relaxed);
                            let _ = etx.send(Event::LinkDown);
                            break;
                        }
                    }
                }
            }));
        }

        let sink_tx = otx.clone();
        let mut bridge = Bridge::new(resolve, Box::new(move |b| {
            let _ = sink_tx.send(b);
        }));
        if let Some(tap) = tap {
            bridge = bridge.with_tap(tap);
        }
        let stats = bridge.stats();
        let bridge = {
            let etx = etx.clone();
            thread::spawn(move || bridge.run(erx, etx))
        };

        otx.send(bridge_frame(true)).context("starting the relay")?;
        Ok(Relay { events: etx, out: Some(otx), stop, link_down, stats, bridge: Some(bridge), io })
    }

    pub fn stats(&self) -> Stats {
        self.stats.lock().unwrap().clone()
    }

    /// The USB link failed (cable out, the game closed, the PSP went to sleep).
    pub fn link_down(&self) -> bool {
        self.link_down.load(Ordering::Relaxed)
    }

    /// Tells the PSP the relay stops (if it can still hear it), drops every connection
    /// and waits for the threads.
    pub fn stop(mut self) {
        if let Some(out) = self.out.take() {
            if !self.link_down() {
                let _ = out.send(bridge_frame(false));
            }
        }
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.events.send(Event::Stop);
        if let Some(b) = self.bridge.take() {
            let _ = b.join();
        }
        for t in self.io.drain(..) {
            let _ = t.join();
        }
    }
}
