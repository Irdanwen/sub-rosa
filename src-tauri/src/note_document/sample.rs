//! A note that holds every block, for the writers' tests and for the export
//! proof (`SUBROSA_EXPORT_SAMPLE_DIR=… cargo test --lib export_sample --
//! --ignored` writes it as PDF and Word, A4 and Letter).

use image::ImageFormat;

use super::assets::fixtures::{picture, Memory};

pub const PHOTO: &str = "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg";
pub const DIAGRAM: &str = "a1b2c3d4-e5f6-5789-8abc-def012345678.png";
pub const STICKER: &str = "0c9d8e7f-6a5b-5c4d-8e3f-2a1b0c9d8e7f.webp";
pub const ABSENT: &str = "11111111-2222-5333-8444-555555555555.png";

pub fn assets() -> Memory {
    let mut memory = Memory::default();
    memory
        .0
        .insert(PHOTO.into(), picture(ImageFormat::Jpeg, 1200, 800, false));
    memory
        .0
        .insert(DIAGRAM.into(), picture(ImageFormat::Png, 640, 360, true));
    memory
        .0
        .insert(STICKER.into(), picture(ImageFormat::WebP, 300, 300, false));
    memory
}

/// One chapter: every block, nested where the editor lets them nest.
pub fn chapter(number: usize) -> String {
    format!(
        "# Chapter {number}: the quarterly review\n\n\
Our **revenue** grew by *twelve percent*, with ~~no~~ one ==notable== exception: the `legacy_import` job. \
See [the dashboard](https://example.com/dashboard?q={number}) for the full numbers, and write to [the team](mailto:team@example.com).\n\
A line break inside the paragraph keeps the same block.\n\n\
## Decisions\n\n\
1. Ship the new onboarding in January\n\
2. Hire two engineers\n   1. One for the platform\n   2. One for the mobile apps\n\
3. Close the old office\n\n\
- Budget is approved\n  - With a 5 % reserve\n    - Reviewed every month\n- Café, crème brûlée, « guillemets » and € all print\n\n\
- [x] Send the minutes\n- [ ] Book the venue\n- [ ] Draft the press release\n\n\
## Figures\n\n\
| Region | Q3 | Q4 | Change |\n|:--|--:|--:|:-:|\n| Europe | 1,204 | 1,388 | +15 % |\n| North America | 2,310 | 2,402 | +4 % |\n| Asia and Pacific, including the new offices in Singapore and Sydney | 845 | 1,010 | +20 % |\n| `Total` | **4,359** | **4,800** | +10 % |\n\n\
![The team at the offsite, by the lake](note-asset:{PHOTO}){{width=70%}}\n\n\
> [!TIP]\n> Read the figures with the reserve in mind.\n>\n> - It covers two months\n> - It is reviewed in March\n\n\
> [!WARNING]\n> The legacy import fails on files over 2 GB.\n\n\
> A quote from the customer: *\"the best release this year\"*, said on the call.\n\n\
:::columns\n:::column\n### What went well\n\nThe launch, the support queue and the new pricing page.\n\n![Funnel](note-asset:{DIAGRAM})\n:::\n:::column\n### What to improve\n\n- Release notes\n- Handover between teams\n\n> [!CAUTION]\n> Do not change two prices at once.\n:::\n:::\n\n\
<details>\n<summary>Appendix: how the numbers were counted</summary>\n\n\
Every order is counted once, on the day it was paid.\n\n```sql\nSELECT region, SUM(total)\nFROM orders\nWHERE paid_at >= '2026-07-01'\nGROUP BY region;\n```\n\n</details>\n\n\
<https://example.com/reports/q4-{number}>\n\n\
![](note-asset:{STICKER}){{width=20%}}\n\n\
---\n\n\
Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. \
Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. \
Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.\n\n\
Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum. \
Curabitur pretium tincidunt lacus, nulla gravida orci a odio, nullam varius turpis et commodo pharetra.\n\n\
<!-- pagebreak -->\n"
    )
}

/// Thirty pages and more: a contents list, then chapters until the note is
/// long enough, one picture missing from the device.
pub fn long_note() -> String {
    let mut note = String::from(
        "[[toc]]\n\nThis report gathers the quarter's notes. One chart has not reached this device yet:\n\n",
    );
    note.push_str(&format!(
        "![Missing chart](note-asset:{ABSENT}){{width=50%}}\n\n<!-- pagebreak -->\n"
    ));
    for number in 1..=12 {
        note.push_str(&chapter(number));
    }
    note
}
