# Changelog

## 1.2.3 — 2026-12-17

The month you pick is the month invoiced (each change has a regression test):

- After an invoice is made, the form stays on its month. Before, it moved to the month after the latest invoice, so pressing Generate again made an invoice for the next month (or, after picking December again, for December of the next year).
- A second invoice for a month that already has one needs an explicit confirmation for that month. Before, it was only a hint and Generate went ahead.
- An invoice for a month after the current one needs an explicit confirmation.
- The month is picked from one list of months (“December 2026”), not a month list plus a draggable year.
- Replace Existing File generates the invoice the dialog asked about, even if the form changed meanwhile, and is not offered when the file is the PDF of another invoice in the history.
- The email preview and the bottom bar show the invoice's month next to its number.

## 1.2.2 — 2026-11-27

Bug fixes from a review pass (each one has a regression test):

- A date typed into a date field is used even when you generate right away (⌘S or Generate) without leaving the field.
- Each invoice is emailed to its own client's address (Settings › Recipients). The Email settings address is now only a fallback for a client without one; before, every invoice went to the first client.
- Backup and restore no longer fail when a stored file name contains “..” (e.g. a company name ending in a dot).
- An IBAN written with spaces is refused when the payment details are confirmed (it is never changed automatically); before, it was accepted and every invoice then failed verification.
- Text the PDF check would reject is reported in the form before Generate: other dates or amounts, a second bank-account-like code, tabs, and characters the invoice font cannot print (e.g. Georgian).
- Sending a copy over SMTP no longer moves a Paid or Archived invoice back to Sent.
- A preview that finishes after the form was cleared or became invalid no longer reappears.
- No “Hi ,” greeting when the client has no contact name.
- “US$” is accepted only for dollar amounts.
- Spark: the attachment is confirmed only from the draft's attachments list, not from the file name appearing anywhere.

## 1.2.1 — 2026-11-27

- Preview: with no amount entered the preview is empty instead of showing an earlier invoice, and the “last valid version” banner names what to fix instead of pointing at “highlighted fields”.
- “Already invoiced” hint lists the invoice numbers and explains skipped months (e.g. “December 2026 (#39) is invoiced too, so the next month without an invoice is January 2027”).
- Release notes start with install instructions; a release whose tag is moved gets its assets replaced.
- Guards against committing keys: pre-commit hook, `.gitignore`, gitleaks on every push, GitHub push protection.

## 1.2.0 — 2026-11-27

- **SMTP sending (advanced):**
  - Gmail is the default (`smtp.gmail.com:465`, SSL/TLS) and the username is prefilled with the sender address.
  - A link opens Google's app-password page; the password is stored only in the system keychain; Test Login sends nothing.
  - With SMTP, mail goes out only from the email preview's Send button: Create Email is refused and there is no automatic retry. A sent invoice is marked Sent.
- **Email preview:** a dialog showing the exact message (From, To, subject, body and attachment), plus a live PDF/Email switch on New Invoice.
- Spark: the hint now says that the Triage access needed for automatic attachments comes with Spark Pro.
- The mail app list is tall enough to show every option.
- **Updates from GitHub releases** (fastframe-update): daily check (can be turned off), Download Update, Restart to Update with automatic rollback. Releases are verified with an Ed25519 signature over `checksums.txt`; tampered signatures and files are refused (checked end to end against a local feed). Release scripts: `scripts/release.sh`, `scripts/sign-checksums.sh`, `.github/workflows/release.yml`. Asset names: `invoice-generator-v<version>-macos-universal.dmg`, `invoice-generator-v<version>-<arch>-unknown-linux-gnu.tar.gz`. `invoice-generator --version` prints the version.
- The clipboard hint has a close (×) button.
- **“PDF on the clipboard” hint:** with Gmail in the browser or Spark (manual attach), a small window appears above all apps for 20 seconds: “The invoice PDF is on the clipboard — press ⌘V to attach”. It never takes focus, so ⌘V goes to the message.
- SMTP is listed first in the mail options and marked as recommended.
- **PDF font:** Avenir Next is no longer used. The PDF uses the bundled Inter (free, SIL OFL) on every platform, and there is no font setting. The pixel and glyph-position comparisons with the Avenir original were removed; import, verification and re-import of the references stay.
- Removed the Recipient Name field: `{{recipient_name}}` uses the recipient's contact name from Settings › Recipients; new `{{recipient_first_name}}`.
- Email with a breakdown now opens with a short greeting: “Hi Jordan,” and “Here is the breakdown for November 2026:”, using the first word of the recipient's contact name (just “Hi,” when there is none).
- Removed the tax rate fields (New Invoice and Settings): tax is always 0. The PDF keeps the original design's Tax column and “Tax $ 0.00” line.
- **Removed unverified mail options:** Outlook, Thunderbird, xdg-email, mailto and System Default. Kept: Apple Mail, Gmail in the browser, Spark, SMTP — each checked end to end. A saved removed option becomes Apple Mail (macOS) or Gmail in the browser (Linux).
- No mail app: when the mail app is missing or has no account, the error offers **Open in Gmail** and **Always Use Gmail in the Browser** (remembered). Apple Mail that was never set up is not launched, so its account wizard does not appear.
- New app icon (invoice sheet with a verified badge), drawn as SVG in `packaging/icon/AppIcon.svg`; the window and Linux icons use it too.

- Email breakdown: optional name–amount lines (subscription, lessons, insurance…) listed in the email with a Total line. They are never printed in the PDF.
  - When lines are filled in, the invoice amount is their sum and the Amount field is locked, so the email total and the PDF total cannot differ.
  - Blocking checks: every line needs a name and a valid, unambiguous amount; the sum must equal the invoice total (validator), and compose refuses to create an email if they differ.
  - Lines carry over from the latest invoice and are stored in history; `{{breakdown}}` places the list in a custom email template; otherwise the email body is the list alone.
- Email layout with a breakdown: `- Name: $23.60` lines, a blank line, `Total: $3,456.60`, then the signature — no greeting text.
- Settings → Email → **Send From**: a list of the accounts configured in Apple Mail, loaded automatically, with a warning for accounts that have no outgoing server (Mail cannot send from them) and the server each account sends through. Long addresses are truncated instead of widening the form.
- The sending account is a setting of this computer: re-sending an older invoice uses the current choice.
- Fix: reading the account list from Mail failed with AppleScript error -1700.
- Apple Mail: drafts are created visible from the start (a hidden draft could stay hidden behind a full-screen window).

## 1.1.0 — 2026-11-27

- New interface:
  - light and dark themes with a consistent palette;
  - card layout, labelled fields and clear primary and secondary buttons;
  - status badges and inline error messages.
- Onboarding is a three-step wizard with a drop zone.
- History:
  - adaptive table that never overflows next to the details panel;
  - grouped actions in the details panel.
- Settings: section navigation, sticky Save bar, and side-by-side review of payment detail changes.
- The PDF font setting is removed; the app uses the standard font automatically.
- The minimum window size is 1100×700.
- New automated layout test for overlaps and overflow on every screen.
- Spark: drafts are now created through Spark's official `spark` CLI with the PDF attached and confirmed (needs Triage access for the account); mailto remains the fallback.
- Fixes:
  - re-sending an old invoice now uses the current mail app setting;
  - the preview is cleared after generation;
  - amount errors are shown under the amount field.

## 1.0.0 — 2026-11-27

First release.

### Platform

- Rust and egui with fastframe (dirs, log, instance, fonts, text and file), for macOS and Linux.
- A Swift/SwiftUI prototype is kept on the `swift-prototype` branch.

### PDF

- Native PDF engine reproducing the reference invoice design: krilla for writing and rustybuzz for shaping, with word-by-word shaping to match the original.
- Independent PDF verification with hayro: per field, per glyph position, whole page, semantics, and a visual check of the payment lines.

### Domain and storage

- Exact money handling (integer cents) and a regional amount parser that flags ambiguous input.
- Calendar dates without time zones, plus automatic billing dates with per-field overrides.
- SQLite storage with atomic numbering: numbers are never reused, and revisions are kept.

### Features

- Import of earlier invoices: rule-based, with duplicate detection.
- Onboarding: confirmation of profiles and payment details.
- Email:
  - Apple Mail (attachment confirmed);
  - Gmail web and Spark (manual attachment, file revealed and copied);
  - Outlook and Thunderbird (not verified);
  - xdg-email and mailto fallback.
- Backup and restore with checksums and a safety backup.

### Testing and packaging

- UI tests with egui_kittest.
- Real-document and visual regression tests.
- Universal macOS app and DMG (ad-hoc signed, not notarized), and a Linux tarball.
