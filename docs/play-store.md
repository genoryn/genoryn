# Google Play submission preparation

Reviewed against official documentation on **14 December 2026**. This is a release-preparation record, not an approval, legal opinion or completed Play Console submission. The store owner must verify the remaining account, data-handling and jurisdiction facts before submitting.

The owner confirmed on 14 December 2026 that there is **no Google Play Console account yet**. This release therefore prepares an AAB, localized listing drafts and graphics for a future upload. It does not create an account, submit an app or establish availability on Google Play.

## Product and artifacts

Genoryn Krypton is a self-custodial GNR wallet. Its Android interface provides balances, receive, send, history, local wallet creation/restoration, encrypted backup import/export and optional biometric unlock. It does not offer custody, trading, fiat purchases, mining, lending, staking or investment returns. Recovery words and transaction signing stay on the device. No hosted Genoryn login is required.

- Package: `io.genoryn.wallet`; release network: mainnet, with no network selector.
- Submit the **Play release AAB**, not the website APK or any debug/devnet build. New Play apps use Android App Bundles. [Google Play bundle requirements](https://support.google.com/googleplay/android-developer/answer/9844279?hl=en)
- Play builds must omit `REQUEST_INSTALL_PACKAGES`, the APK installer provider and GitHub APK download/install code. Their updates are delivered by Google Play. Direct-distribution APKs have a separate signed-update implementation. [Device and Network Abuse](https://support.google.com/googleplay/android-developer/answer/16559646?hl=en), [restricted installer permission](https://support.google.com/googleplay/android-developer/answer/12085295?hl=en)
- The project targets API 36. New apps and updates have required API 36 since 31 August 2026. [Target API requirement](https://support.google.com/googleplay/android-developer/answer/11926878?hl=en)
- Both native ABIs, `arm64-v8a` and `x86_64`, must have 16 KiB-compatible ELF segments and APK ZIP alignment. Validate APKs generated from the AAB as well as the direct APK, and test a 16 KiB device image. The current Android page specifies a 1 February 2027 update-enforcement date; do not rely on that deadline instead of testing. [16 KiB support](https://developer.android.com/guide/practices/page-sizes)

## Developer account and financial declaration

Google requires an **organization developer account** for cryptocurrency software wallets. Its registration requires a real organization identity and D-U-N-S number, with verified contact details. A source repository or pseudonym is not a substitute. The repository currently describes an open-source project, so no company identity is inferred here. [Account type requirements](https://support.google.com/googleplay/android-developer/answer/13634885?hl=en), [verification information](https://support.google.com/googleplay/android-developer/answer/10840893?hl=en)

Complete Financial features in Play Console. Declare **Cryptocurrency wallet**; the Android app does not provide an exchange. Do not select “no financial features.” The declaration applies to closed/open testing and production. Assess any additional categories against the final Console questions and actual behavior. [Financial features declaration](https://support.google.com/googleplay/android-developer/answer/13849271?hl=en)

Google's October 2026 crypto guidance provides a **non-custodial software wallet** option in country-specific forms. This implementation appears designed for that option because users alone retain keys and authorize payments. The publisher must confirm that classification, preserve supporting architecture documentation and meet applicable local rules. Do not claim a license, regulatory exemption or worldwide availability without evidence. Select only reviewed distribution countries; respond truthfully to any additional Console forms. [Cryptocurrency exchange and wallet policy guidance](https://support.google.com/googleplay/android-developer/answer/16329703?hl=en)

The often-cited 12-testers/14-days production-access requirement concerns personal accounts created after 13 November 2023. It does not replace the organization-account requirement for this product. Internal testing, closed testing and physical-device checks remain useful even when that particular personal-account rule does not apply. [Personal-account testing rule](https://support.google.com/googleplay/android-developer/answer/14151465?hl=en)

## Signing continuity

The direct APK and Play version use the same package name. To preserve installation/update continuity, configure Play App Signing with the **existing Android app-signing identity**, rather than accepting a newly generated unrelated app key. Use a separately registered upload key for routine future bundle uploads if desired. The public certificate can be compared safely; private signing material must not be put in source, logs, chats or releases. Enrollment is an owner-controlled Play Console procedure and is not performed by these build scripts. [Android signing guidance](https://developer.android.com/studio/publish/app-signing)

The project's offline post-quantum release key is separate from Android app signing. It is never provided to Google Play. Do not confuse an AAB upload signature, the Play-installed APK signer and the project's signed checksum manifest.

## Privacy and Data safety evidence

Published policy URL: `https://genoryn.io/privacy#android` (must be deployed and publicly reachable before submission). The same policy is available in all ten existing site languages. Link it from the listing and inside the app. It identifies the app, local storage, network transmission, third parties and deletion limits. Confirm the publisher identity, actual hosting practices, retention and privacy contact mechanism before final submission. [User Data policy](https://support.google.com/googleplay/android-developer/answer/10144311?hl=en)

Google defines collection in terms of off-device transmission, including SDK behavior. Local-only processing and qualifying end-to-end encrypted content have specific exclusions, while pseudonymous and ephemeral off-device processing still require careful classification. “Non-custodial” does not by itself justify a “no data collected” answer. IP-address categories depend on how the IP is actually used. [Data safety definitions](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en)

| Data or action | Observed implementation | Submission treatment to verify |
|---|---|---|
| Recovery words, private keys, wallet passwords | JNI/Rust wallet engine; local encrypted wallet files, no secret-upload API | Local-only; never request real user secrets for review |
| Wallet balance and decrypted history | Calculated/read locally from verified chain data | Do not claim a central balance/profile database |
| Node requests | HTTPS to configured nodes, normally genoryn.io; app-version user agent; requests contain chain heights, proof/subtree identifiers and sometimes transaction/short-address identifiers | Network endpoint sees IP, timing and request data; confirm logs, retention, CDN processing and relevant identifier/financial-data classifications |
| Shielded payments | Signed transaction broadcast; encrypted amounts/memos; public fees, commitments, nullifiers and timing | Assess encrypted-content exclusion separately from public transaction metadata; chain records are persistent |
| Publish short address | User action publishes a public full-address mapping | Public address can identify a wallet; disclose the feature, purpose and persistence |
| Camera | User-initiated local QR scanning through ZXing | No camera-frame upload in the app; optional runtime permission |
| Biometrics | Android Keystore and BiometricPrompt | App receives authentication results, not biometric templates |
| Backups and sharing | System document picker and Android share chooser after user action | Chosen document/cloud provider or recipient app has its own practices; assess user-initiated sharing exception, not a blanket exemption |
| Diagnostics and advertising | No analytics/ad/crash-upload SDK declared in current app dependencies | Recheck final dependency graph; do not include Android/Google system collection as app-owned telemetry without examining it |
| Direct APK updates | GitHub metadata/download requests, no wallet values in them | Direct channel policy disclosure; these requests must be absent from Play code |
| Google Play updates | Google Play manages distribution | Review any added Play SDK's disclosures; record the final Play dependency graph |

The checked-in Caddy configuration passes the client IP to the node for request budgeting and places genoryn.io behind Cloudflare. It does not establish all live CDN log-retention settings. **Owner verification required:** real node/CDN/support retention, any location inference, analytics outside this repository, and whether providers process data only on the publisher's behalf. Never fabricate those answers or submit the form automatically from this table.

Creating a local wallet is not creating a hosted service account. Explain this in App access. Local deletion is Android Clear storage/uninstall; users must first preserve recovery material. Published blockchain records and exported backups are not removed by uninstalling. If future versions add hosted account creation, add the required in-app and web account-deletion flow before release.

## Store listing and reviewer access

Localized drafts are in `apps/krypton-android/play/listings.json`: title, short description and full description for English, German, French, Spanish, Portuguese, Russian, Turkish, Simplified Chinese, Japanese and Korean. Have speakers review translations before broad distribution. No Georgian locale is added. Suggested category: Finance; no ads or in-app digital purchases in this build. The owner must supply a verified support email, actual publisher details and truthful content-rating/target-audience answers.

Artwork must show the Android wallet actually submitted. Use the existing monochrome mark and colors. Prepare a 512×512 high-resolution icon, 1024×500 feature graphic without alpha, and at least two accurate phone screenshots. Screenshot dimensions must be 320–3840 pixels, with longest side at most 2.3 times the shortest. Avoid awards, rankings, “guaranteed safety,” profit promises, Play badges or fabricated balances. Debug/devnet screenshots are QA evidence, not final listing assets. [Store preview requirements](https://support.google.com/googleplay/android-developer/answer/9866151?hl=en)

The prepared graphics kit is `apps/krypton-android/play/graphics/`; its README and manifest record dimensions and screenshot provenance. The icon uses a full-square 32-bit PNG with no pre-applied outer mask or shadow; feature graphic and phone captures use opaque 24-bit PNG. The phone screenshots show an isolated, empty mainnet wallet in the release UI, with no invented balances or payment records. They do not contain recovery words or receive addresses. Recreate them when the submitted UI changes, and review them against the final AAB before upload. [Play icon specifications](https://developer.android.com/distribute/google-play/resources/icon-design-specifications)

Reviewer instructions (adapt exact labels to the submitted locale):

1. No server account, email, phone number, subscription or invitation is required. Open the app and select Create new wallet.
2. Choose a disposable local password, record the generated 24 words privately, and complete the recovery confirmation. Do not send the words or password to the developer.
3. The empty mainnet wallet exposes balance, Receive with QR/address, Send, History, Security and Settings. Do not deposit funds merely to inspect the UI.
4. Review recipient/amount/fee validation with an empty wallet. A real payment requires GNR; the release has no hidden testnet or demo-balance switch. Provide a truthful test report or a review demonstration if Google requests deeper transaction evidence.
5. Under Security, inspect encrypted backup export/import, optional biometric unlock and automatic locking. A device without enrolled strong biometrics can use the password.
6. Settings contains all ten languages, dark/light themes, privacy/support links and the Google Play update entry. It must not offer APK download or unknown-source installation.
7. After testing, preserve or intentionally discard only the disposable wallet's recovery material. Clear app storage/uninstall to remove its local data.

## Release acceptance record

Complete these with evidence from the final commit; unchecked items are not claims of completion:

- [ ] Play release AAB builds with API 36, no debug flag, no devnet path, real native libraries and no APK-installer permission/provider/code.
- [ ] Validate the AAB; generate and install test APKs from it; inspect the merged manifest, package/version and app signer.
- [ ] Verify 16 KiB native/ZIP alignment and run on an actual 16 KiB image.
- [ ] Pass native funded devnet tests, Android JNI lifecycle/recovery tests, locale/amount tests, and final crash-free UI tests. Keep evidence distinct from mainnet behavior.
- [ ] Test release minification, offline startup, background/lock transitions, QR permission denial, denied biometric authentication, backup cancellation, process death and update cancellation.
- [ ] Test at least one physical arm64 phone with the 256 MiB password derivation and transaction proof generation; record latency and memory behavior.
- [ ] Deploy and check the privacy URL, support link, final screenshots and accurate listings.
- [ ] Owner completes organization verification, support email, Financial features, country forms, Data safety, App access, content rating and target audience.
- [ ] Enroll the intended app-signing key, upload to an internal track and inspect Play's pre-launch report before production review.

Store approval, review timing and any requested supporting documents remain Google's decision. Recheck linked policy pages immediately before submission; this dated record does not replace them.
