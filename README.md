# Invoice Generator

**Your monthly invoice, done in one step.** Type the amount, check the preview, press one button. You get a finished PDF and an email draft ready to send.

![New Invoice screen: the amount on the left, the live PDF preview on the right](docs/screenshots/new-invoice.png)

A small desktop app for macOS and Linux. No account, no subscription, no cloud: your invoices stay on your computer.

## Who it's for

Freelancers and contractors who send the **same kind of invoice to the same client every month**. Only the amount and the dates change, yet each month you still:

- copy last month's file and hunt for every date to update;
- work out the next invoice number;
- re-check the bank details, because one wrong digit in an IBAN means a payment that bounces or goes missing;
- export a PDF, write the email, attach the file and hope it's the right one.

Invoice Generator does all of that for you. You only type the amount.

## How it works

### 1. Set it up once

Enter your details, your client and your bank details once. If you already have invoices in this app's layout, just drop them in: it reads everything from them, including the last invoice number, and you only check and confirm.

Starting from scratch? Skip the import and fill everything in under Settings.

![Setup: earlier invoices dropped in, all fields found](docs/screenshots/onboarding.png)

### 2. Every month: type the amount

The month, invoice number, dates, service period and file name are filled in automatically. The preview on the right is the real PDF, updated as you type.

Type the amount however you like: `3456.60`, `3 456,60` and `3,456.60` all work, and the app shows how it read it. If the input is ambiguous, like `3,456`, it asks you instead of guessing.

### 3. Press "Generate & Create Email"

The PDF is saved to `Documents/Invoices` and an email draft opens. With Apple Mail the PDF is already attached; with Gmail it's on the clipboard, so you press ⌘V in the message. **The app never sends anything by itself:** you read the draft and press Send.

![Email preview: greeting, breakdown, total and the attached PDF](docs/screenshots/email.png)

## What you get

A clean, one-page PDF with real, selectable text:

<img src="docs/screenshots/sample-invoice.png" alt="Sample invoice PDF" width="520">

And an email like this one. The optional **email breakdown** lists what the amount is made of (work, subscriptions, insurance). It appears only in the email, never in the PDF, and the total always matches the invoice:

```
Hi Jordan,

Here is the breakdown for December 2026:

- Software development: $2,682.00
- Design tool (subscription): $774.60

Total: $3,456.60

Best regards,
Alex
```

## Why you can trust it

- **Every PDF is checked before it's saved or sent.** The app reads the finished file back and compares each field, the bank details and the amounts with what you entered. If anything is off, it stops and tells you what.
- **Your bank details don't change by accident.** Editing them shows a before/after comparison that you have to confirm.
- **Nothing is overwritten.** If a file with the same name exists, you choose: replace, save as v2 or cancel.
- **Your data stays with you.** No account, no tracking. The only thing the app checks online is whether an update is out (you can turn that off).

## Everything else

- **History.** Every invoice in one list: search, filter by year or status, mark as sent or paid, reopen the PDF, or start next month's invoice from an old one.

  ![Invoice History with the details of one invoice](docs/screenshots/history.png)

- **Mail apps.** Apple Mail (PDF attached automatically), Gmail in the browser, Spark, or sending straight from the app over SMTP.
- **Currencies.** USD, EUR and GBP.
- **Backups.** One file with all your settings, history and PDFs. Restore it in a click (the SMTP password isn't included, it stays in the system keychain).
- **Updates.** The app updates itself and checks that every release is signed.
- **Shortcuts.** ⌘N new invoice, ⇧⌘S generate and create email, ⌘F search history.

**Good to know:** the app makes one invoice design, the one in the example above: one line item, a payment block with bank, SWIFT, IBAN and a Georgian TIN line. There are no templates, logos or custom layouts.

## Install

**macOS** (11 or later, Apple Silicon or Intel)

1. Download the `.dmg` from the [latest release](https://github.com/Halvanhelv/invoice-generator/releases/latest).
2. Drag **Invoice Generator** to Applications.
3. The first time, macOS blocks the app because it isn't notarized by Apple. Right-click it and choose **Open**, then **Open** again, or allow it in System Settings › Privacy & Security.
4. With Apple Mail, macOS asks once whether the app may use Mail. Click **Allow**.

**Linux** (x86_64)

Download the `.tar.gz` from the [latest release](https://github.com/Halvanhelv/invoice-generator/releases/latest), unpack it and run `./install.sh`. No root needed. For email, use Gmail in the browser or SMTP. The Linux build passes all tests but hasn't been tried much on a real desktop yet, so reports are welcome.

## If something goes wrong

| Problem | What to do |
|---|---|
| "Invoice Generator is not allowed to control Mail" | System Settings › Privacy & Security › Automation › Invoice Generator › turn on Mail. |
| The app refuses to generate the PDF | Nothing was saved. The message names the field to fix, usually text that's too long to fit. |
| Two signatures in the email | Turn off "Append the signature" in Settings › Email. |

## More

- [Full reference](docs/Reference.md): every feature, email setup for each mail app, where data is stored, security, building from source, tests and releases.
- [Technical notes](docs/Technical.md): how the PDF is drawn and verified.
- [Changelog](CHANGELOG.md)
