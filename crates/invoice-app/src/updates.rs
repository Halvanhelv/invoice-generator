//! Updates from the app's GitHub releases, through fastframe-update: check, verify the publisher's
//! signature over `checksums.txt`, download, then hand off to the helper, which swaps the app,
//! relaunches it and rolls back if the new version does not start.
//!
//! Nothing is downloaded or installed without a click. The only automatic network call is the
//! daily check, which the user can turn off (Settings › General › Updates).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use fastframe_update::{MacConfig, Prepared, Release, ReqwestTransport, Source, UpdateConfig, Updater};

/// Where releases are published.
pub const REPOSITORY: &str = "Halvanhelv/invoice-generator";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The command-line name, the asset prefix and the `--version` answer: `invoice-generator <version>`.
pub const SLUG: &str = "invoice-generator";
/// A loopback feed for end-to-end tests (`http://127.0.0.1:<port>`). Signatures are still required.
pub const FEED_ENV: &str = "INVOICE_GENERATOR_UPDATE_FEED";
const DAY: i64 = 24 * 60 * 60;

pub const CONFIG: UpdateConfig = UpdateConfig {
    macos: MacConfig { bundle_ids: &["dev.local.InvoiceGenerator"], executable_names: &[], legacy_bundle_names: &[] },
    // Releases sign checksums.txt (scripts/sign-checksums.sh). Nothing is downloaded from a
    // release whose signature does not verify against this key.
    publisher_key: Some(include_str!("../../../packaging/update-public-key.hex")),
    ..UpdateConfig::new(REPOSITORY, "Invoice Generator", SLUG, VERSION)
};

pub fn release_page(version: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/tag/v{version}")
}

fn updater() -> anyhow::Result<Updater> {
    // A generic User-Agent: nothing about the user is sent.
    let transport = ReqwestTransport::new(reqwest::blocking::Client::builder().user_agent(format!("InvoiceGenerator/{VERSION}")))?;
    let mut updater = Updater::new(CONFIG, transport);
    if let Ok(feed) = std::env::var(FEED_ENV) {
        updater = updater.with_source(Source::local(&feed)?);
    }
    Ok(updater)
}

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    UpToDate,
    /// A newer, signed release. `blocked`: why this copy cannot replace itself (then the release
    /// page is offered instead).
    Available { release: Release, blocked: Option<String> },
    Downloading { version: String, received: u64, total: u64 },
    /// Downloaded and verified, waiting for "Restart to Update".
    Ready { version: String, prepared: Option<Prepared> },
    /// Handed to the helper: the app quits.
    Restarting,
    Failed(String),
}

enum Event {
    Checked(Result<Option<(Release, Option<String>)>, String>),
    Progress(u64, u64),
    Downloaded(String, Result<Prepared, String>),
    HandedOff(Result<(), String>),
}

pub struct Updates {
    pub state: State,
    /// Disabled in tests and `--mock-email` mode: no network.
    pub enabled: bool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    ctx: egui::Context,
    /// Arguments the new version is relaunched with (e.g. `--data-dir`).
    relaunch: Vec<String>,
    /// Set when the user chose a manual check (then "up to date" is shown).
    pub asked: bool,
}

impl Updates {
    pub fn new(ctx: egui::Context, enabled: bool, relaunch: Vec<String>) -> Self {
        let (tx, rx) = channel();
        Updates { state: State::Idle, enabled, tx, rx, ctx, relaunch, asked: false }
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking | State::Downloading { .. } | State::Restarting)
    }

    /// Whether a scheduled check is due (`last` is the Unix time of the last check).
    pub fn due(automatic: bool, last: i64, now: i64) -> bool {
        automatic && (last <= 0 || last > now || now - last >= DAY)
    }

    pub fn check(&mut self, asked: bool) {
        if !self.enabled || self.busy() {
            return;
        }
        self.asked = asked;
        self.state = State::Checking;
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<Option<(Release, Option<String>)>> {
                let u = updater()?;
                let Some(release) = u.check()? else { return Ok(None) };
                // Only a release whose checksums carry the publisher's signature is offered.
                let verified = u.verify(&release)?;
                let blocked = u.installable(&verified).err().map(|reason| reason.to_string());
                Ok(Some((release, blocked)))
            })();
            let _ = tx.send(Event::Checked(result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    pub fn download(&mut self) {
        let State::Available { release, blocked: None } = &self.state else { return };
        let release = release.clone();
        let version = release.version.clone();
        self.state = State::Downloading { version: version.clone(), received: 0, total: 0 };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress_ctx = ctx.clone();
            let result = updater().and_then(|u| {
                u.download(&release, move |received, total| {
                    let _ = progress_tx.send(Event::Progress(received, total));
                    progress_ctx.request_repaint();
                })
            });
            let _ = tx.send(Event::Downloaded(version, result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    /// Hands the verified download to the helper; the app must quit once this succeeds.
    pub fn restart(&mut self) {
        let State::Ready { prepared, .. } = &mut self.state else { return };
        let Some(prepared) = prepared.take() else { return };
        self.state = State::Restarting;
        let (tx, ctx, args) = (self.tx.clone(), self.ctx.clone(), self.relaunch.clone());
        std::thread::spawn(move || {
            let result = updater().and_then(|u| u.handoff(prepared, args));
            let _ = tx.send(Event::HandedOff(result.map_err(|e| format!("{e:#}"))));
            ctx.request_repaint();
        });
    }

    /// Applies finished work. Returns true when the app should quit (the helper took over).
    pub fn poll(&mut self) -> bool {
        let mut quit = false;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Checked(Ok(None)) => self.state = State::UpToDate,
                Event::Checked(Ok(Some((release, blocked)))) => self.state = State::Available { release, blocked },
                Event::Checked(Err(e)) => self.state = State::Failed(e),
                Event::Progress(received, total) => {
                    if let State::Downloading { received: r, total: t, .. } = &mut self.state {
                        (*r, *t) = (received, total);
                    }
                }
                Event::Downloaded(version, Ok(prepared)) => self.state = State::Ready { version, prepared: Some(prepared) },
                Event::Downloaded(_, Err(e)) => self.state = State::Failed(e),
                Event::HandedOff(Ok(())) => quit = true,
                Event::HandedOff(Err(e)) => self.state = State::Failed(e),
            }
        }
        if matches!(self.state, State::Downloading { .. }) {
            self.ctx.request_repaint_after(Duration::from_millis(250));
        }
        quit
    }

    /// The newer version on offer, for the sidebar badge.
    pub fn offered(&self) -> Option<&str> {
        match &self.state {
            State::Available { release, .. } => Some(&release.version),
            State::Downloading { version, .. } | State::Ready { version, .. } => Some(version),
            _ => None,
        }
    }
}
