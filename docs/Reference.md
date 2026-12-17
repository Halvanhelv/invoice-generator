# Invoice Generator: full reference

Everything the [README](../README.md) leaves out: every feature, how email works with each mail app, data and backups, security, building, testing and publishing releases.

## Features

- **New Invoice**: the amount field has focus on launch. The month, year, number, dates and service period are calculated automatically, and each can be changed and reset individually. A live preview shows the real PDF (zoom, Fit to Page, Fit to Width, Open in Viewer, Print).
- **Amount parsing** accepts `3456.60`, `3456,60`, `3 456,60`, `3 456.60`, `3,456.60`, `3.456,60`, `3456,6`, `3 456,6` and `3456`, including no-break and narrow no-break spaces. The app always shows how it read the value. Ambiguous input such as `3,456` needs an explicit confirmation.
- **PDF engine**: native rendering that reproduces the original invoice design: page size, layout, typography, colors, table and summary. Text stays real, selectable and searchable, with embedded font subsets. Output is byte-for-byte deterministic.
- **Verification of every PDF** before it is saved or mailed:
  - every field read back at its position, glyph by glyph;
  - the whole page checked for extra or stale text;
  - exactly one IBAN, and the payment details match the confirmed profile;
  - the payment lines and amounts rendered and compared visually;
  - a SHA-256 of the file stored in the history.
- **Email**:
  - Apple Mail: draft with the PDF attached, and the attachment is confirmed;
  - Gmail in the browser: compose window prefilled; the PDF is shown in Finder and copied for drag or paste;
  - Spark: with Triage access (Spark Pro) a draft with the PDF attached; otherwise the message opens and the PDF is pasted by hand;
  - SMTP: the app sends the email itself from the preview (Gmail by default);
  - only options checked end to end are offered.
- **History**:
  - search, sorting, filters by year, status and client;
  - open, reveal, export the original PDF, create email, duplicate, create next, edit as new revision, mark Sent or Paid, archive, delete with confirmation.
- **Import** earlier invoice PDFs (open or drag and drop, several at once). Extraction is rule-based. Missing fields are never invented, and duplicates are detected.
- **Settings**: General, Sender, Recipients, Payment Details (edit → review diff → confirm), Invoice, Email (with a live preview), Data (backup and restore).
- **Backup and restore**: one file contains everything, including the PDFs, with checksums. A safety backup is written before every restore.
- **Keyboard shortcuts**:

  | Shortcut | Action |
  |---|---|
  | ⌘N | New Invoice |
  | ⌘S | Generate PDF |
  | ⇧⌘S | Generate & Create Email |
  | ⌘O | Import |
  | ⌘P | Print (opens the viewer) |
  | ⌘, | Settings |
  | ⌘F | Search history |

## Architecture

```
crates/
  invoice-core/            everything except the UI (no GUI dependencies)
    src/money.rs           exact money (integer cents), regional amount parser
    src/dates.rs           calendar dates (no time zone), billing periods, defaults
    src/model.rs           profiles, payment details (+ IBAN/SWIFT checks), settings, snapshots, totals
    src/validation.rs      the editable draft → validated, immutable InvoiceSnapshot
    src/templates.rs       {{variable}} templates (no code execution), safe file names
    src/pdf/fonts.rs       font resolution, shaping (rustybuzz), measurement, wrapping
    src/pdf/layout.rs      pure function snapshot → positioned elements (measured from the original)
    src/pdf/render.rs      krilla: elements → PDF bytes
    src/pdf/reader.rs      hayro: text layer with glyph positions; rasterization
    src/pdf/verify.rs      PDFVerifier
    src/pdf/visual.rs      pixel diff for visual regression
    src/import.rs          PDF import (deterministic parsing)
    src/store.rs           SQLite storage + the app's own PDF copies
    src/export.rs          export with conflict handling and rollback, numbering
    src/backup.rs          backup / restore
    src/email.rs           email composition + client adapters
    src/service.rs         InvoiceService: the transactional operations
  invoice-app/             egui UI (thin): app shell, New Invoice, History, Settings, Onboarding
packaging/                 icon, Info.plist, entitlements, Linux .desktop + installer
scripts/                   build-macos.sh, build-linux.sh
docs/Technical.md          design decisions in detail
```

## Requirements

- **To run on macOS:** macOS 11 or later, on Apple Silicon or Intel (the app is a universal binary).
- **To run on Linux:** x86_64 or aarch64 with X11 or Wayland. For email, use Gmail in the browser or SMTP.
- **To build:** Rust 1.98 or later.

## Installation

### macOS

1. Download `invoice-generator-<version>-macos-universal.dmg` from the [latest release](https://github.com/Halvanhelv/invoice-generator/releases/latest) (or build it with `scripts/build-macos.sh`) and open it.
2. Drag **Invoice Generator** to Applications.
3. The app is **ad-hoc signed and not notarized** (no Apple Developer ID was available), so on first launch macOS blocks it. Right-click the app → **Open** → **Open**, or allow it in System Settings › Privacy & Security.
4. The first time you create an email, macOS asks whether Invoice Generator may control Mail. Click **Allow**. The first export to `~/Documents/Invoices` may also ask for access to Documents.

Rebuilding the app changes its ad-hoc signature, and macOS may then ask for the Automation permission again.

### Linux

Run `scripts/build-linux.sh` on Linux, or in Docker:

```sh
docker run --rm -v "$PWD":/src -w /src rust:1.99 scripts/build-linux.sh
```

Then unpack `dist/invoice-generator-*.tar.gz` and run `./install.sh`. It installs into `~/.local` and needs no root.

## Build instructions

```sh
scripts/build-macos.sh   # dist/Invoice Generator.app + dist/Invoice-Generator-<version>.dmg
cargo run -p invoice-app # development build
```

## Running tests

```sh
cargo test --workspace
```

- **Unit and integration tests** cover money, dates, validation, templates, email, PDF generation and verification, storage, backup, and the acceptance scenarios A–G.
- **UI tests** (`crates/invoice-app/tests/ui.rs`) drive the real app through its accessibility tree with `egui_kittest`. They use an isolated data folder, synthetic data and a recording mail client.
- **Layout test** (same file) renders every screen and every Settings tab at 1100×700, 1280×820 and 1600×1000. It fails if any visible text, button or field overlaps another or leaves the window.
- **Real-document tests** (`crates/invoice-core/tests/reference.rs`) need your original invoices in the git-ignored `LocalReference/` folder, or `INVOICE_REFERENCE_DIR` pointing elsewhere. Without them they are skipped. Their artifacts go to the git-ignored `QA/artifacts/`.

## Initial configuration

On first launch, onboarding asks you to:

1. Drop or choose your earlier invoice PDFs.
2. Check the extracted sender, client, product and next number, and add the contact name for the greeting.
3. Check every payment detail, tick the confirmation box, and click **Confirm and Start**.

If the imported invoices contain different payment details, nothing is chosen for you and you enter the correct values yourself. After onboarding, the next month's invoice with the next number is ready.

## Importing existing invoices

Use **Invoice History › Import PDFs…** (⌘O) or drop PDFs on the window. Review the extracted values. Fields that could not be read stay empty — fill them in or untick the file. Imports never change your settings or payment details. A PDF whose payment details differ from yours is flagged but kept as it is.

## Generating invoices

1. Type the amount.
2. Check the preview.
3. Press **Generate & Create Email** (⇧⌘S) or **Generate PDF** (⌘S).

The PDF is saved to the export folder (default `~/Documents/Invoices`) and the app keeps its own copy. If a file with the same name exists, you choose **Replace**, **Save as v2** or **Cancel** — nothing is ever overwritten silently. A file that is the PDF of another invoice in the history is never replaced: only **Save as v2** or **Cancel** are offered.

The month you pick is the month invoiced:

- After an invoice is made, the form stays on that month; it never moves to another month by itself.
- A month that already has an invoice asks before a second one (**Make another invoice for …**). To change an invoice, use **Edit as New Revision** in History instead: it keeps the number.
- A month after the current one asks too (**Invoice … in advance**).
- Each confirmation is for that month only: picking another month asks again.

## Email integration

### Sending with SMTP (advanced)

Settings › Email › Mail app › **SMTP — send from this app**. Gmail is filled in by default (`smtp.gmail.com`, port 465, SSL/TLS) and the username is your sender address.

1. Open **Create an app password in your Google Account →** (Google needs 2-Step Verification), create a password and paste it into **Password**, then **Save Password**. The password is kept only in the system keychain, never in the app's data or backups.
2. **Test Login** logs in without sending anything.
3. With SMTP, **Generate & Preview Email** shows the final email. Nothing is sent until you press **Send to …** in that preview. There is no automatic retry.

Other providers: enter their server, port and security (SSL/TLS or STARTTLS). Plain, unencrypted connections are allowed only to a relay on this computer (`localhost`).

### Email preview

- New Invoice: the **PDF / Email** switch above the preview shows the email the form will produce.
- History and the result panel: **Preview Email** shows the exact message, including From, To, subject, body and the PDF attachment with its size.

### Email breakdown

The New Invoice screen has an optional **Email breakdown** card: name–amount lines such as subscriptions, insurance or lessons. They appear only in the email, never in the PDF:

```
- Design tool (Subscription): $23.60
- Insurance: $51.00
- Development: $3,182.00

Total: $3,256.60

Best regards,
Alex
```

When lines are filled in, the invoice amount is their sum (the Amount field is locked), so the email Total always equals the PDF total. The generator refuses to continue if a line has no name or an invalid amount, and the email step refuses to create a message whose breakdown total differs from the invoice. Lines carry over from the latest invoice.


| Option | How | Attachment | Verified here |
|---|---|---|---|
| Apple Mail (macOS) | AppleScript, values passed as arguments | attached and **confirmed**: Mail reads back exactly 1 attachment, the recipients and the subject | yes |
| Gmail in the browser | `mail.google.com` compose URL | by hand: the PDF is copied to the clipboard as a file (⌘V in the message) and shown in Finder | yes, including ⌘V attaching the PDF |
| Spark (macOS) | Spark's `spark` CLI with the PDF streamed in, read back; without Triage access the message opens via Spark | attached and confirmed with Triage access (Spark Pro); otherwise ⌘V by hand | manual path: yes. Automatic path: needs Spark Pro, not checked |
| SMTP | sent by the app over TLS, only from the preview's Send button | attached; the server accepts the message | yes (Gmail, real delivery) |

Outlook, Thunderbird, xdg-email, mailto and “System Default” were removed in 1.2.0 because they could not be verified. A setting saved for one of them becomes Apple Mail on macOS and Gmail in the browser on Linux.

When the mail app fails (not set up, no account, no permission), the invoice stays saved. The error offers **Open in Gmail** and **Always Use Gmail in the Browser**, plus **Try Again**, **Reveal PDF**, **Copy Subject** and **Copy Body**. Retrying never creates a second invoice.

To choose a Gmail account, put its address in **Settings › Email › Send From**. For Apple Mail, pick one of Mail's accounts in the same list.

## Updates

The app updates itself from its GitHub releases (`Halvanhelv/invoice-generator`), through fastframe-update:

- **Check:** once a day, unless you turn it off in **Settings › General › Updates**, or with **Check for Updates**. This is the app's only automatic network request; it sends a generic User-Agent and nothing about you.
- **Install:** **Download Update**, then **Restart to Update**. A helper waits for the app to quit, swaps the app, starts the new version and rolls back if it does not start. Your data stays where it is.
- **Safety:** every release's `checksums.txt` is signed with the publisher's Ed25519 key. The app refuses a release whose signature does not match the key built into it (`packaging/update-public-key.hex`) or whose file does not match its checksum.
- **Linux:** the `.tar.gz` (and `install.sh`) put `invoice-generator-portable.txt` beside the program so the updater may replace it.
- **Ad-hoc signed builds:** after an update macOS asks again for Keychain access to the SMTP password (choose “Always Allow”). A DMG downloaded in a browser may be blocked by Gatekeeper because the app is not notarized; updates installed by the app are not affected.

### Publishing a release

1. Bump `version` in `Cargo.toml`, add a `## <version>` section to `CHANGELOG.md`, commit.
2. Locally: `scripts/release.sh` builds the macOS image and writes `dist/release/` with `checksums.txt` and `checksums.txt.sig`; upload these to the GitHub release `v<version>`.
3. Or push the tag `v<version>`: `.github/workflows/release.yml` builds macOS and Linux, signs and publishes. It needs the repository secret `UPDATE_SIGNING_KEY` (the PEM private key).

Keys never enter the repository: `.gitignore` excludes key files, `scripts/hooks/pre-commit` refuses commits that add a private key or token (enable it once per clone with `git config core.hooksPath scripts/hooks`), and the `secret-scan` workflow runs gitleaks on every push.

The private key lives outside the repository in `~/.config/invoice-generator/update-signing-key.pem`. **Back it up**: without it no installed copy will accept a new release.

## macOS permissions

The app is not sandboxed and runs with the hardened runtime and the `com.apple.security.automation.apple-events` entitlement.

- **Automation (Mail):** macOS asks once per app. If you deny it, the app shows how to allow it in System Settings › Privacy & Security › Automation.
- **Accessibility:** not used.
- **Contacts:** not used.
- **Mailbox access:** none.
- **Network access:** only the daily update check (can be turned off) and SMTP, if you choose it.

## Data storage

| Platform | Location |
|---|---|
| macOS | `~/Library/Application Support/dev.local.Invoice-Generator/` |
| Linux | `$XDG_STATE_HOME/invoicegenerator/` (default `~/.local/state/invoicegenerator/`) |

The folder contains:

| Path | Contents |
|---|---|
| `Database/invoices.sqlite` | settings, payment details (and their history), invoices and revisions |
| `Invoices/<invoice>/<revision>/<file>.pdf` | the app's own copy of every final PDF |
| `Backups/` | safety backups (before a restore or a schema migration) |
| `Recovered/` | files left by an interrupted save |
| `invoice-generator.log` | events only — never amounts, bank details, addresses or email text |

`Settings › Data › Reveal Data Folder` shows the exact location.

## Backup and restore

- **Settings › Data › Export Backup** writes one `.invoicebackup` file. It contains settings, profiles, payment details, history, revisions, templates, every PDF and the schema version, with SHA-256 checksums. **It contains personal and financial data — store it safely.** Nothing is uploaded anywhere.
- **Restore Backup** validates the format, version and checksums, asks for confirmation, writes a safety backup of the current state, then replaces the data.

## Security considerations

- Payment details are stored exactly as entered. They are never trimmed, re-cased, transliterated or "fixed". They change only through the edit → review → confirm flow.
- Every PDF is verified independently before it is saved or mailed. If any check fails, export and email are blocked and the specific failure is shown.
- Templates do plain `{{variable}}` substitution and never execute code. Unknown variables are errors.
- File names are sanitized into a single path component, so no path traversal is possible.
- Email values reach AppleScript only as `argv`, never as script text. Process arguments are passed without a shell. An injection test proves a hostile payload is echoed, not executed.
- Real invoices, reference PDFs, QA artifacts and backups are git-ignored. Tests use synthetic data only.

## Known limitations

- **PDF font:** the PDF uses Inter (SIL Open Font License), bundled with the app, on every platform. The layout follows the original design; the original's Avenir Next letterforms are not reproduced. There is no font setting.
- **Linux checks:**
  - The whole test suite, including the headless UI tests, passes on Linux aarch64 in Docker.
  - The Linux GUI was not started on a desktop.
  - Releases ship an x86_64 Linux build.
- **Gmail** cannot receive a file from another app. The PDF must be dropped or pasted into the message by hand, and the app cannot confirm it.
- **Spark** attaches the PDF automatically only when the account has “Triage” access in Spark › Settings › AI Agents. Without it, the PDF is attached by hand.
- **Apple Mail** reports the number of attachments in a new draft but not their names. Confirmation means "exactly one attachment, from a file whose checksum was verified a moment before".
- **UI deviations from a native AppKit app:**
  - Settings is a section of the main window, not a separate window.
  - There is no native menu bar beyond the default.
  - Print opens the PDF in the system viewer, where you print.
  - "Copy File" copies the path in the UI (the email fallbacks copy the file itself on macOS).
- **Distribution:** the app is not notarized (no Developer ID).

## Troubleshooting

| Problem | What to do |
|---|---|
| “Invoice Generator is not allowed to control Mail” | System Settings › Privacy & Security › Automation › Invoice Generator › enable Mail. After a rebuild of the app, allow it again. |
| Generation is blocked with a verification failure | Nothing was saved. The message names the failing field — usually text too long for the layout, or a font problem in Settings › General. |
| The app cannot open its data | The data folder is shown on screen. Restore a backup or move the folder aside; the original files are untouched. |
| Double signature in Spark | Turn off “Append the signature” in Settings › Email. |

See [Technical.md](Technical.md) for the design decisions and [CHANGELOG.md](../CHANGELOG.md) for the history.
