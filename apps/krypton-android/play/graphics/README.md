# Google Play graphics kit

Prepared for a future Play Console upload. The owner does not yet have a Play Console account; these files do not imply Google Play publication or approval.

- `icon-512.png`: 512 × 512, existing Genoryn monochrome glyph on a full-square background, without a pre-applied outer corner mask or shadow. Opaque 32-bit PNG, as required by the [Play icon specifications](https://developer.android.com/distribute/google-play/resources/icon-design-specifications).
- `feature-1024x500.png`: 1024 × 500, existing brand/font and a real empty mainnet wallet screenshot. The feature graphic uses English text.
- `<locale>/phone-1-home.png` and `phone-2-history.png`: two 1080 × 2400 phone screenshots for each existing app language: `en`, `de`, `fr`, `es`, `pt`, `ru`, `tr`, `zh-cn`, `ja`, `ko`. Choose the corresponding language in Play Console; these folder names are app locale keys, not a prescription for country availability.
- `en/phone-3-home-light.png`: an additional unchanged English Home capture in light mode, also used by the repository's Android preview pair.
- `manifest.json`: dimensions, PNG format, source names and SHA-256 provenance for all 23 PNG files.

The phone screenshots are byte-for-byte copies of real Android captures from an isolated, empty mainnet wallet running the release UI in a separate preview package. They show no fabricated balances or history, no recovery words and no receive address or QR code. The wallet may show an in-progress synchronization; this is the actual captured state. No screenshot is retouched. The feature graphic scales the same Home capture inside a simple frame.

The icon is opaque 32-bit RGBA; feature graphic and phone screenshots are opaque 24-bit RGB PNGs. The phone aspect ratio is 2.222, within Play's maximum 2.3. Review the images against the final submitted AAB, and replace them when the release UI changes. Additional genuine screenshots can be supplied later; the required minimum is two.

To regenerate after running the Android mainnet preview capture:

```powershell
$env:PLAYWRIGHT_DIR = 'C:\Users\maxki\Downloads\genoryn-ref\qa\node_modules\playwright'
node tools/design/play-store-graphics.mjs
```

The renderer uses locally installed Chrome, existing SVG/font assets and `target/design-qa/android-preview/`. It never reads wallet keys or contacts a node. It copies only Home and History captures. See [submission preparation](../../../../docs/play-store.md) for account, privacy, financial declaration, signing and test requirements.
