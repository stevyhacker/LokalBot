# Google sign-in and verification for Gmail

Updated: 2026-11-03. Owner: the LokalBot Google Cloud project's owner.

LokalBot signs in to Gmail with its own Google OAuth client and the read-only Gmail scope, `gmail.readonly`. Google classifies that scope as restricted.

- **Before Google verifies the app:** the client works for at most 100 users, and each of them first sees an "unverified app" screen.
- **After verification:** anyone can sign in without that screen.
- **Renewal:** Google repeats the review every 12 months.

This document covers the one-time setup, the answers to give in Google's submission, and what the app must keep true to stay verified.

## Review status

- **Submitted:** October 29, 2026.
- **Google's reply:** on November 2, 2026, Google emailed its standard checklist, naming no specific failure. The review continues after a reply to that email or an updated request in Cloud Console.
- **Corrected since then:** the scope answer below no longer mentions Personal Context suggestions from sent mail, which were planned but never built. If the submitted text still has that sentence, correct it.
- **Settings moved:** Email has been at Settings → Email since November 1, so a video recorded before then shows the earlier location.

## Client choice

Google requires the **iOS** client type for macOS apps ([Google Sign-In for iOS and macOS](https://developers.google.com/identity/sign-in/ios/start-integrating)). That client type has no client secret. Its sign-in returns through the client's own URL scheme, `com.googleusercontent.apps.<id>`.

LokalBot shows Google's page in `ASWebAuthenticationSession`, Apple's sign-in sheet, which is what Google's own SDK uses on macOS. The sheet returns only redirects in that scheme (`GoogleSignInSheet`). A client ID is public, so it lives in the source as `GmailOAuth.builtInClientID`.

People who want their own Google Cloud project can still import a Desktop-app client under Settings → Email → Use your own Google OAuth client. That path uses the loopback redirect.

## One-time setup in Google Cloud

Use a Google account that will own LokalBot for the long term, and add a second owner so the project never depends on one person.

1. **Find the project before creating one.** LokalBot's existing project is `lokalbot-512410` (number `158325362655`), confirmed on October 27, 2026. Select it in [console.cloud.google.com](https://console.cloud.google.com). Check its existing OAuth clients before adding one. Only create a new project if the intended owner cannot use this project.
2. **Enable Gmail.** Open **APIs & Services → Library**, choose **Gmail API**, and click **Enable**.
3. **Fill in Branding** (under **Google Auth Platform**):
   - App name `LokalBot` and the user support email. Add the 120×120 app icon (`AppIcon.icns`, exported as PNG) when preparing branding verification; Google's console warns that a logo requires verification outside Testing. The immediate integration setup uses the app name without a logo.
   - Home page `https://www.lokalbot.com`, privacy policy `https://www.lokalbot.com/privacy`, terms `https://www.lokalbot.com/terms`.
   - Authorized domain `lokalbot.com`, and the developer contact email.

   A project owner must verify `lokalbot.com` in Google Search Console with the same Google account.
4. **Set the Audience.** Choose **External**, then **Publish app**. While the project is in Testing, Google expires every sign-in after 7 days.
5. **Set Data access.** **Add or remove scopes** → add `https://www.googleapis.com/auth/gmail.readonly`, and nothing else.
6. **Create the client.** Go to **Clients → Create client → iOS**:
   - name `LokalBot for Mac`;
   - bundle ID `me.dotenv.LokalBot`;
   - leave App Store ID and Team ID empty.
   - App Check is not enabled. Leave **Use this client for an AI-powered agent** off: this client connects the user's read-only email feature, not Google MCP tools or actions on the user's behalf. A future Google agent workflow must use a separate client.
7. **Put the client ID in the source.** Copy the client ID (`…apps.googleusercontent.com`) into `GmailOAuth.builtInClientID`.
   - The Dev build (`me.dotenv.LokalBot.dev`) signs in with the same client, because Google checks the bundle only with App Check, which LokalBot doesn't use.
   - If Google ever refuses it, register a second iOS client for the Dev bundle.

From then on, a release with the client ID gives one-click Gmail sign-in to the first 100 users, each behind the unverified-app screen.

## Setup and integration check: October 27, 2026

- **Google Cloud setup completed:** reused the active project above and enabled Gmail API. Before setup, its Credentials page listed no OAuth clients. Branding has LokalBot's name, support/contact account, homepage, privacy and terms links, and authorized domain `lokalbot.com`. Audience is **External / In production**; Data Access contains only `https://www.googleapis.com/auth/gmail.readonly`. The owner approved Google's User Data Policy. Restricted-scope verification has not been submitted.
- **Domain ownership completed:** Google Search Console confirmed ownership of `lokalbot.com` for the same account that owns the Cloud project. A dedicated TXT record was added through Cloudflare; keep that record so verification remains valid.
- **Native client configured:** `LokalBot for Mac`, type **iOS**, bundle `me.dotenv.LokalBot`, public ID `158325362655-2mgcaii20niarfkaj9kl8966m4h58k3s.apps.googleusercontent.com`. Google's saved iOS URL scheme is `com.googleusercontent.apps.158325362655-2mgcaii20niarfkaj9kl8966m4h58k3s`, matching the implementation. The public ID is in `GmailOAuth.builtInClientID`; no client secret, token, credential JSON or plist was committed.
- **Live policy:** the public privacy page still lacks the draft PR's **Email from Gmail** disclosure. Deploy that disclosure before shipping Gmail integration or submitting verification.
- **Automated checks:** 79 focused email tests passed in an isolated Swift package containing the unchanged production email sources and their existing dependencies (only logging replaced). They use synthetic mail, an in-memory secret store, and temporary encrypted files. The production-client regression fails if the client ID is unset. Hosted app build, unit tests and day-in-the-life checks also cover this PR; UI tests run on hosted macOS after the PR is ready.
- **Reconnect correction:** Google [revokes the account's grant across the entire Cloud project](https://developers.google.com/identity/protocols/oauth2/web-server#tokenrevoke), including newly issued tokens. Reconnect therefore saves the new tokens without revoking the old ones. Replaced refresh tokens remain in the Keychain solely for Disconnect, which deletes local credentials and mail before attempting every retained revocation. The regression fails with the old save behavior restored, then passes with the fix.
- **Real Google integration passed:** a native probe compiled from this PR's production `GoogleSignInSheet`, OAuth, Gmail, sync, encrypted-store and disconnect sources used the Dev bundle ID with the same iOS client. A person completed both Google consent prompts. Both native redirects and code exchanges succeeded; refresh and reconnect succeeded; Google returned exactly `gmail.readonly`; three sent conversations (three messages) were synchronized, followed by history replay. All 12 Gmail API calls were bodyless `GET`s and returned HTTP 200. Disconnect deleted the temporary encrypted mail and in-memory credentials, Google confirmed revocation, and a later refresh failed with HTTP 400 `invalid_grant`. See the [sanitized live report](../reports/validation/gmail-oauth-2026-10-27.json).
- **Limits of that live check:** it used an isolated temporary library, an ephemeral encryption key and an in-memory secret store. It did not exercise production Keychain persistence, the full installed app's Settings UI, calendar-attendee queries, or real mailbox synchronization for multiple accounts. The installed app was not changed or released. Those device/UI checks, deployment of the Gmail privacy disclosure, and the hosted UI gate remain before shipping.

For live integration testing, use a willing test account and an isolated library, keep the scope exactly `gmail.readonly`, limit the first scan, and record only request status/counts. Do not record tokens, authorization codes, message bodies, or private attendee addresses in PR evidence. Check the native callback, force one refresh, repeat sign-in, run a small first sync followed by history replay, then Disconnect and confirm local deletion and Google grant removal. This testing does not submit restricted-scope verification.

## When to submit

Submit once a release includes the first feature that reads mail: the "From email" rows and email evidence in the meeting brief (branch `claude/gmail-meeting-brief`). Google's reviewers need to see the scope used by a feature people can see. Before that release, LokalBot only counts conversations, which would not justify the scope.

Before submitting:

- Check that the live privacy page at `https://www.lokalbot.com/privacy` shows the **Email from Gmail** section and the Limited Use statement. Google reads the deployed page.
- Make sure the home page still links to the privacy page.
- Record the demo video from a release build that contains the client ID.

## Submission answers

**How LokalBot uses the scope:**

> LokalBot is a local-first macOS app that prepares people for their meetings. When a person connects a Gmail account, LokalBot downloads, onto their own Mac, the conversations they wrote in and the conversations that involve the people on their calendar. It uses those conversations to show, before each meeting, what is still open with those people: questions they were asked, promises made, and dates agreed. All processing happens on the person's Mac. LokalBot has no server; mail and tokens never leave the device, and mail is not sent to any AI provider.

**Why `gmail.readonly` and not a narrower scope:**

> The briefs need the text of messages, which `gmail.metadata` doesn't return; metadata alone can't tell what was asked or agreed. LokalBot never changes mail, so it doesn't request `gmail.modify`, `gmail.compose`, `gmail.send`, or the full `https://mail.google.com/` scope. `gmail.readonly` is the narrowest scope that returns message bodies.

**Approved use case:**

> LokalBot enhances the email experience for productivity purposes, one of the approved uses of Gmail scopes in Google's Workspace policy, which gives generative AI summaries as an example. It is not an integration platform.

**Data handling answers:**

- **Stored on servers?** No. Data is stored only on the user's device, encrypted with AES-GCM under a key in the macOS Keychain. Tokens are in the Keychain.
- **Shared with third parties?** No. There are no transfers, no advertising, no human access, and no AI or machine-learning training.
- **Aggregated or anonymized data?** Only conversation and message counts, shown in Settings and written to the log on the Mac. Nothing aggregated or anonymized leaves the Mac.
- **Why keep conversations the person wrote in?** So a brief is ready when someone in them joins a later meeting. Only conversations with a meeting's attendees reach the brief.
- **Retention:** a rolling 90-day window. Disconnect deletes the account's mail and tokens immediately and revokes the grant at Google.

## Demo video

Record in English, at 1080p or higher, as one continuous take, and upload it to YouTube as unlisted. The shots:

1. **The client.** Open the Google Cloud console's **Clients** page with the `LokalBot for Mac` client ID visible. Then show the same ID in the source (`GmailOAuth.builtInClientID` on GitHub). The macOS sign-in sheet shows the page's host but not the full URL, so this proves which client is being reviewed.
2. **The app's home page and privacy page.** Scroll to **Email from Gmail**.
3. **The notice.** In LokalBot, open **Settings → Email → Add Gmail account…** and show the notice that explains what is read.
4. **The consent screen.** Click **Continue**. Google's consent screen appears in the sign-in sheet. Show all of it, with the language set to English at the bottom left and the read-only Gmail permission listed.
5. **The first check.** After sign-in, show the account in Settings and the "Checked … · N conversations" line.
6. **The feature.** Open **Today** before a meeting with someone you have emailed, and show the brief's email section citing those threads. This shot can only be filmed once that feature exists.
7. **Disconnect.** Click **Disconnect…** and confirm, then show the account and its mail gone. Then show **myaccount.google.com/permissions**, where LokalBot no longer has access.

## Security assessment

Google's restricted-scope pages say a security assessment (CASA) is the final step of the review. The assessment is at assurance level AL1 or AL2 and is renewed every year ([Security Assessment](https://support.google.com/cloud/answer/13465431)). Google's pages disagree on who needs it. The restricted-scope page describes the requirement for apps that can reach restricted data "from or through a third-party server". The Security Assessment help page and the November 2 checklist apply it to apps requesting restricted scopes, without mentioning servers.

LokalBot has no server, so it may be exempt. Ask Google to confirm in the reply. Google decides during the review, so plan for an assessment anyway.

Keep these true; they are also what an assessment looks for:

- tokens and mail encrypted at rest, in the Keychain and as sealed files;
- TLS-only requests to Google's hosts, with no cross-origin redirects followed;
- no credentials or message text in logs;
- deletion on Disconnect.

## What the app must keep true

These come from Google's [User Data Policy](https://developers.google.com/terms/api-services-user-data-policy) and [Workspace API policy](https://developers.google.com/workspace/workspace-api-user-data-developer-policy). Later email work must preserve them.

| Requirement | How LokalBot meets it |
| --- | --- |
| Request the narrowest scope | `gmail.readonly` only (`GmailOAuth.scope`). The client sends only `GET` requests (`GmailSyncTests.testEveryRequestIsAReadOnlyGetToGmail`). |
| Disclose use in the privacy policy, linked from the consent screen | PRIVACY.md and `Website/public/privacy.html`, section **Email from Gmail**, with the Limited Use statement. |
| Show a timely disclosure in the product | The **Connect a Gmail account?** notice before Google's page opens (`EmailSettingsSection`). |
| Use data only for features people can see | The Settings account list, and the meeting brief's "From email" rows and excerpts (`EmailMeetingContext`). Every new use updates the privacy policy first and asks the person. |
| No transfers, no ads, no human reading | Mail never leaves the Mac. Nothing sends it anywhere. |
| Keep mail out of other features | Only the Today card and Settings read the mailbox. Automatic screen capture skips LokalBot's own windows (`shouldSkipAutomaticSelfCapture`), so the brief's rows don't enter screen memory. Only the developer `--shot-test` command can bypass that; a user-facing Capture Now would have to keep skipping these windows. |
| No AI or ML model training | LokalBot trains no models, and mail-derived text goes only to models on the user's Mac. |
| Encrypt data and tokens at rest | `EmailStore` (AES-GCM, `email-key` in the Keychain); tokens in the Keychain (`KeychainEmailSecretStore`). |
| Honor deletion | Disconnect deletes locally first, then revokes (`EmailController.disconnect`). Mail older than 90 days ages out. |
| Protect against prompt injection | The brief's prompt marks mail as quoted evidence (`EmailMeetingContext.promptSection`). Its system prompt forbids following instructions in mail and says only lines marked "you" are the user's words. Lines that give orders to the writer are removed before generation (`PlantedInstructions`), and chat control tokens in mail are sent as plain text. The brief generator has no tools, generation refuses remote models, and mail never reaches Agent Mode. |
| Keep contact details current and act on Google's notices | The project owner's email in Branding; respond within Google's deadlines or API access is lost. |

Remote AI models are the one open question. Google allows a transfer that provides a feature the person can see, if they consent. LokalBot's current position is simpler: mail-derived text goes only to local models. Changing that needs a privacy-policy update, a per-feature opt-in, and a note in the next re-verification.

## Timeline

1. Now: create the project and client, then add the client ID to `GmailOAuth.builtInClientID`. Releases sign in with LokalBot's client, up to 100 users.
2. When the brief's email section ships: record the video and submit. Restricted-scope review "can take several weeks" ([restricted-scope verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification)), plus any security assessment.
3. Every year: Google's re-verification and assessment. Update this document if scopes, data use, or storage change.
