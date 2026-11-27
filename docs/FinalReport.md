# Final report — Invoice Generator 1.0.0 (2026-11-27)

## Implementation summary

**Platform.** A Rust desktop app for macOS and Linux: egui UI on fastframe (dirs, log, instance, fonts, text, file). The user asked to rewrite the app from Swift to Rust; the Swift prototype is on the `swift-prototype` branch.

**Core crate (`invoice-core`).**
- Exact money and a regional amount parser.
- Calendar dates and automatic dates.
- Validation of the draft into an immutable snapshot.
- Templates and safe file names.
- Native PDF engine: krilla + rustybuzz.
- Independent PDF reader and verifier: hayro.
- Rule-based PDF import.
- SQLite storage with atomic numbering and revisions.
- Export with conflict handling and rollback.
- Backup and restore.
- Mail options: Apple Mail, Gmail (web), Spark, SMTP. Outlook, Thunderbird, xdg-email and mailto were removed in 1.2.0 (unverifiable).
- The transactional `InvoiceService`.

**App crate (`invoice-app`).**
- Onboarding (import, review of profiles, payment confirmation).
- New Invoice (editor, live preview, actions).
- Invoice History (search, filters, sorting, actions, import review).
- Settings (General, Sender, Recipients, Payment Details, Invoice, Email, Data).
- Keyboard shortcuts and background jobs.

**Packaging.**
- Universal macOS `.app` and `.dmg`, ad-hoc signed with the hardened runtime.
- Linux tarball with a `.desktop` file and a user-level installer.
- Icon, README, CHANGELOG, technical documentation.

## Architecture decisions

- **Native PDF rendering instead of editing the original as a template.** The original's bold font is a Type 3 font without a font program, and its Regular subsets are partial. Replacing values would leave old text in the text layer (docs/Technical.md §1).
- **Measured, not guessed.** Glyph advances of macOS Avenir Next equal the original's. The original was shaped word by word, and the generator reproduces that.
- **The verifier never trusts the generator.** It recomputes the layout from the snapshot and reads the bytes with an independent reader.
- **Stored PDFs are protected by SHA-256.** They are not re-verified with today's fonts, so changing fonts or restoring a backup on another system never locks old invoices.
- **Numbering.** A separate `used_numbers` table under `BEGIN IMMEDIATE` makes numbers atomic, never reused, and safe with several windows or processes.
- **Email values never enter script text.** AppleScript gets them as `argv`; other programs as process arguments, with no shell.
- **No sandbox.** A sandbox would block reliable Apple Events to Mail with files and writing to export folders. Hardened runtime is on, with the Apple Events entitlement only.

## PDF fidelity

Measured against the October original with the same renderer (hayro) for both documents (`QA/artifacts/visual-diff.txt`, `glyph-geometry.txt`).

**Text.** All 27 lines of the original are reproduced. Every word starts within 0.25 pt; the worst is 0.19 pt, in the sender address line. The payment lines differ by 0.000–0.063 pt.

**Ink geometry at 600 dpi.**
- Centroid shift is at most 0.17 pt in every region.
- Ink mass ratio is 0.998–1.007.

**Pixel diff at 150 dpi (tolerance 48/255).**

| Area | Differing pixels |
|---|---|
| Whole page | 0.55 % |
| Payment details | 0.84 % |
| Any other region | 2.6 % at most |

The differences are anti-aliasing and hinting at glyph edges: the original's bold text is a Type 3 font rendered by Chrome. `diff.png` shows no structural difference. **No claim of 100 % pixel identity is made.**

**Text layer.** The generated December invoice was read by three independent extractors:
- hayro (the verifier);
- poppler `pdftotext`;
- Apple PDFKit.

All three return every payment line, `Beneficiary’s`, the IBAN and the amounts letter for letter. The original itself extracts as `Bene\0ciary` in PDFKit.

**Payment details.** Both originals carry identical payment details. Import, round trip and the generated invoices reproduce them exactly. A deliberately altered IBAN (Scenario G) is caught by four separate checks.

## Email integration

| Client | Status |
|---|---|
| Apple Mail | Verified with the real Mail on macOS 15.7.4, real invoice data and a hardened-runtime bundle. The draft opened; Mail reported 1 attachment, the expected recipients and the expected subject. Mail does not expose attachment names, so confirmation means exactly one attachment from a file whose SHA-256 was checked right before attaching. |
| Gmail (browser) | Verified: the compose window opened with recipient, subject and body. The PDF is put on the clipboard as a file and selected in Finder. Attaching it is manual and was not tested. |
| Spark | Verified: the compose window opened with recipient, subject and body. Attachment is manual. Spark adds its own signature (see README). |

No message was ever sent. All real test drafts went to `spike-test@example.com`.

## Test results

**macOS 15.7.4 (Apple Silicon): 75 tests, 75 passed, 0 failed, 0 skipped.**

| Suite | Passed |
|---|---|
| Domain | 31 |
| PDF | 15 |
| Real-document and visual regression | 4 |
| Service (scenarios A–G, numbering, storage, backup) | 19 |
| UI (egui_kittest, through the accessibility tree) | 6 |

**Linux (Debian, aarch64, Docker `rust:1.99`): `cargo test --workspace`, 74 tests, 74 passed, 0 failed.**

- The run used the tree from just before the last domain test was added, so it counts 30 domain tests instead of 31.
- The osascript injection test is macOS-only.
- The release binary was built: `dist/invoice-generator-1.0.0-linux-aarch64.tar.gz` (ELF aarch64).
- An x86_64 Linux build was not made.
- The GUI was not started on a Linux desktop.

**Manual and end-to-end checks.**
- Real October and November PDFs imported. History [38, 37], next number 39, next period December 2026.
- "3 456,6" → `Doe Invoice December 2026.pdf`. Generation plus full verification plus re-verification of the stored copy took 128 ms (release build).
- The real `.app` was launched (onboarding screen).
- Mail, Gmail and Spark drafts as described above.

**Not done manually.** A full click-through of the final `.app` with real Mail. The same code paths are covered by the UI tests plus the bundle test above.

## Security review

**Risks addressed.**
- Script injection through templates or email fields: `argv` only, plus a test that a payload is echoed, not executed.
- Path traversal through file name templates: sanitized to one path component, with tests.
- Silent overwrite: conflict dialog, plus rollback of replaced files.
- Stale or hidden values in the PDF: whole-page word check.
- Look-alike characters: per-glyph and visual checks.
- Partial writes: atomic write plus read-back hash.
- Corrupted database or newer schema: refused with a clear message.
- Damaged backup: checksums.

**macOS permissions.** Automation for Mail (asked on first use) and the Documents folder (first export to `~/Documents/Invoices`). The app does not use Accessibility, Contacts, the network, or mailbox access.

**Personal and financial data.**
- Stays in the local data folder only.
- Logs contain events only.
- Backups are labelled as sensitive.
- Real PDFs and QA artifacts are git-ignored.
- An audit of all branches found no bank or personal data. The only exception is the contact first name from the spec, in one older commit of a dev example.

## Build artifacts

- `dist/Invoice Generator.app` (universal: arm64 + x86_64)
- `dist/Invoice-Generator-1.0.0.dmg`
- `dist/invoice-generator-1.0.0-linux-aarch64.tar.gz` (built in Docker; x86_64 Linux not built)
- Commands: `scripts/build-macos.sh`, `scripts/build-linux.sh`, `cargo test --workspace`
- Installation: see the README. The app is not notarized, so on first launch use right-click → Open.

## Known limitations

See README › Known limitations. In short:

- **Fonts:** since 1.2.0 the PDF uses the bundled Inter everywhere (Avenir Next removed).
- **Linux checks:** the GUI and its mail clients were not run.
- **Gmail and Spark:** the attachment is added by hand.
- **Missing features:**
  - no Share action;
  - Print opens the system viewer;
  - Settings is a section of the main window, not a separate window;
  - the Draft status exists but is not used.
- **Distribution:** no notarization.
- **Service-level only:** Scenarios D and F are tested at service level, not through the UI.

## Final verification

Each statement below was checked by a test or a measurement.

- **Scenario A:** import, history [38, 37], next number 39. Tested through the UI and with the real PDFs.
- **Scenario B:** "3 456,6", number 39, period 12/1/2026–12/31/2026, due 2027-01-01, `$ 3,456.60` four times, correct file name, payment details identical. Tested through the UI and with the real PDFs.
- **Scenario C:** real Apple Mail draft with the attachment, nothing sent.
- **Scenarios D–G:** service-level tests, plus the hardened-runtime Mail test for C/F.
