# C2 color experiments

Three independent color edits of [C2](../C2.png), created October 6, 2026.
All three use C2's lower-right composition. The reference pose, crop,
silhouette, expression, and headphone geometry
were specified as invariants. Each returned image is preserved unchanged at
its native **1254 × 1254** dimensions.

| Treatment | Capybara | Headphones and eyes | Background | Image | Exact prompt |
| --- | --- | --- | --- | --- | --- |
| Forest and cream | Stone `#E2DCCB` | Muted green `#34865B` | Dark forest `#12221B` | [PNG](C2-forest-cream.png) | [Prompt](C2-forest-cream.prompt.txt) |
| Warm peach | Cream `#EAD8BE` | Espresso `#49362E` | Muted peach `#C68F7B` | [PNG](C2-warm-peach.png) | [Prompt](C2-warm-peach.prompt.txt) |
| Charcoal and lilac | Warm stone `#C6B7A0` | Charcoal `#29292F` | Pale lilac `#D4CCDF` | [PNG](C2-charcoal-lilac.png) | [Prompt](C2-charcoal-lilac.prompt.txt) |

Generated through the built-in `image_gen` service using C2 as the edit
target and IP-as-logo's simple shape and color guidance. The runtime does
not expose the exact model version. Constraints are in the main prompt.
There were no automatic retries, filtering, or resizing. The app mark is
unchanged while the final palette is being explored.
