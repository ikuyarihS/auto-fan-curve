# DESIGN.md - fan-curve app (WPF)
Base: BASE-DESIGN-GUIDE.md (rule IDs refer to it)
Motion: MOTION-GUIDE.md (K IDs refer to it)

The code reads every token below from one place: `MainWindow.Tokens` in `app/MainWindow.cs`. Change a value there and here together.

## Tokens
| Token | Value | Base rule |
|---|---|---|
| color.accent | Windows accent (Fluent `AccentFillColorDefaultBrush`), on the primary action only | C-1, C-2, C-6 |
| color.neutral | Fluent theme brushes (`SubtleFillColorSecondaryBrush`, `SubtleFillColorTertiaryBrush`, `TextFillColorSecondaryBrush`) | C-4, C-7, P-1 |
| color.band.cool dark / light | blue #60CDFF / text #005A9E, graphic #0078D4 (owner: Cool blue) | C-8, C-10 |
| color.band.warm dark / light | orange #FFA44F / text #A04000, graphic #CA5D00 (owner: Warm orange) | C-8, C-10 |
| color.band.hot dark / light | red #FF7B72 / text #A82317, graphic #C42B1C (owner: Hot red) | C-8, C-10, C-20 |
| color.band.tint dark / light | the band colour (light: its graphic tone) at alpha 31 / 20 (of 255) as the stat card fill, plus a 1px band edge; every text on it stays 4.5:1 or more, the dial arc and edge 3:1 or more | C-8, C-10 |
| color.text dark / light | primary #FFFFFF / #1A1A1A, secondary #D0D0D0 / #5C5C5C, tertiary #B8B8B8 / #5C5C5C, error #FF99A4 / #C42B1C | C-8 |
| color.page dark / light | #202020 / #F3F3F3 (headless render fallback when the theme gives none) | C-4 |
| color.error | Fluent `SystemFillColorCriticalBrush` (a bad cell: red border plus a one-line reason) | C-20, F-4 |
| font.ui | Segoe UI Variable (system); icons Segoe Fluent Icons, Segoe MDL2 Assets | Y-14, G-4 |
| text.body / text.dense / text.cue | 14px / 12px / 12px | Y-1 |
| text.hero / text.stat / text.title / text.display / text.icon | 28px / 20px / 28px / 40px / 16px, tabular figures | Y-8 |
| space.scale | 2 (S0: small text offsets and the invalid-box border), 4, 8, 12, 16, 20, 24 | Y-2, G-1 |
| radius.sm / md / pill | 4 / 8 / 12px (md: cards; sm: stat cards nested in the hero card, concentric; pill: the one-line state pill) | E-1, E-6, E-7 |
| border.hairline | 1px (card, pill, segmented track and pill, footer and curve dividers) | E-1 |
| box.max | 240px (a number box, settings or curve table, never stretches past this, so the value stays near its label) | G-1 |
| target.min | 32px (number box, steppers, remove) | I-1 |
| dial.hero / dial.stat / dial.stroke | 128px / 96px / 8px (CP-31 arc gauges in the stat cards; room dial 10 to 40 °C) | CP-31 |
| press.scale | 0.97 | K-16 |
| motion.personality | calm | K-28 |
| motion.feedback | 100ms | K-1, K-16 |
| motion.state | 150ms | K-1 |
| motion.panel | 200ms opacity fade when a Settings section opens (runs under reduced motion too) | K-1, K-4 |
| motion.entrance | 250ms fade with a short rise, cards staggered 40ms apart, first 8 only (CP-22) | K-1, K-9, K-16 |
| repeat.delay / repeat.interval | 400ms / 80ms (number box step buttons held down) | I-3 |
| balloon | 3000ms (tray hint) | Z-25 |
| motion.reduced | Windows "Show animations" off (`SystemParameters.ClientAreaAnimation` false): fade only, no rise | K-4 |
| tooltip.delay | WPF default (about 400ms) | Z-25 |
| segmented.max | 360px wide (Quiet / Balanced / Cool, CP-28) | Z-10 |

## Overrides (by base rule ID)
| Rule | Change | Reason |
|---|---|---|
| Y-3 | 14px body | WPF desktop tool at 96 dpi; Fluent body size is 14px |
| I-1 | 32px targets | desktop mouse and keyboard tool; above the 24px floor |
| A-7 | no `impeccable detect` | WPF, not HTML: the detector cannot read it; its rules are checked on the `--render` PNGs instead |
| K-16 | hover and press feedback from the Fluent control styles | WPF has no CSS transitions; the Fluent theme animates its own states |
| C-10 | the unfilled dial track is decorative (about 1.2:1) | the value arc (3:1 or more on its card), the number and the band word carry the reading; a strong track would compete with the arc |
| G-1 | window MinWidth 480px | layouts are checked from 480px up; below it Windows never sizes the window |
| Z-11 | number boxes instead of sliders for temp and rpm | exact values; sliders were hard to set (owner) |

## Additions (repo-only rules)
| ID | Rule | Token | Self-check |
|---|---|---|---|
| X-1 | Number boxes read min, max and step from the ConfigStore Field table (or ReactiveStore fields), never a second copy | Field.Min / Max / Step | `--ui-probe` steps and clamps match the Field |
| X-2 | Each number box tooltip carries the HOW-TO-TUNE.md "Symptom it fixes" text | Symptoms table | hysteresisC tooltip says "hunting" |
