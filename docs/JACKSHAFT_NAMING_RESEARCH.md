# Jackshaft Naming Research

## Purpose

This note records the current rationale for considering **Jackshaft** as a replacement name for llm-manager.

Reader: a future maintainer, contributor, or release planner evaluating whether to move forward with the name.

Post-read action: decide whether **Jackshaft** should remain on the shortlist, and know what follow-up clearance work is still required before a public rename.

This is not legal advice. It is a practical naming screen based on public search results and package registry checks performed on May 26, 2026.

## What A Jackshaft Is

A jackshaft is an intermediate rotating shaft that transfers power from a driving shaft to a driven shaft. Historically, jackshafts appeared in mills, factories, vehicles, locomotives, boiler controls, and other belt-driven or geared machinery.

The term fits the old machine-shop naming direction because it is:

- Mechanical without being generic.
- Obscure enough to be memorable.
- Historically connected to steam, belts, pulleys, and line-shaft machinery.
- A metaphor for an intermediary component that makes other machines useful.

That metaphor maps well to this product. The app sits between Ollama, LiteLLM, MCP servers, local model storage, GPU capacity, and OpenAI-compatible developer clients. It does not create the raw model power; it transfers, manages, and makes that power usable.

Reference definitions:

- Wikipedia: https://en.wikipedia.org/wiki/Jackshaft
- Dictionary.com: https://www.dictionary.com/browse/jackshaft

## Product Fit

**Jackshaft** avoids the trap of naming the app after its literal feature list. It does not say "local LLM manager," "proxy control panel," or "model browser." That is a strength. Names like Plan 9 work because they create a world around the tool instead of describing a checkbox list.

The strongest associations are:

- Old industrial machinery.
- Power transmission.
- Quiet utility.
- A hidden but essential part of a larger system.
- Something rugged, practical, and a little strange.

The name also leaves room for a distinctive visual identity: belts, pulleys, brass plates, oil-black machinery, handwheels, line-shaft workshops, and native desktop controls.

## Collision Screen

The quick screen found no obvious exact-match software product named **Jackshaft**.

Package registry checks:

- npm: `jackshaft` was not found.
- PyPI: `jackshaft` was not found.
- crates.io: `cargo search jackshaft --limit 5` returned no matching crates.

Public web search results were dominated by descriptive mechanical uses:

- Garage door jackshaft operators.
- Go-kart and motorcycle jackshafts.
- Locomotive jackshafts.
- Boiler combustion control linkages.
- Snowmobile and industrial drive-train parts.

No obvious active exact-match **JACKSHAFT** software trademark appeared in the public searches performed. A formal clearance search should still be run before using the name in a release, package, domain, or trademark filing.

## Known Risks

### Search Noise

Jackshaft is a real mechanical term. Search results include garage doors, motorsports, industrial controls, vehicle parts, and patents. This is not necessarily a legal problem, but it means search visibility would need help from context terms such as:

- Jackshaft app
- Jackshaft local AI
- Jackshaft LLM
- Jackshaft desktop
- Jackshaft model manager

### Pronunciation And Recognition

The word is easy to pronounce once seen, but many users will not know what it means. That is acceptable for a distinctive product name, but the first public README or website should include a short tagline that gives the name context.

Example:

> Jackshaft is a native control panel for your local LLM stack.

### Tone

Jackshaft has a rugged, mechanical sound. That is a good fit if the desired personality is old workshop, local infrastructure, and useful machinery. It is less playful than Goober and less cinematic than Gort.

## Comparison With Other Candidates

### Gort

Gort has excellent retro sci-fi energy, but it is strongly associated with *The Day the Earth Stood Still*. A pending or live GORT trademark application also covers broad software and AI-related categories. It is the cooler poster, but the riskier product name.

### Goober

Goober is charming and more legally plausible than many pop-culture names. A prior GOOBER software trademark was cancelled, but there is an active AI tools directory using Goober branding. Its bigger issue is tone: it may feel too silly for developer infrastructure.

### Flywheel

Flywheel is conceptually strong, but crowded in software and AI. Existing uses include managed WordPress hosting, medical imaging AI, AI workflow automation, and sales AI products. It is too occupied to be comfortable.

### Conrod

Conrod is short for connecting rod and has a good machine-part feel. It should be avoided because Conrod is already a Rust GUI library. That is especially relevant because this project is a Rust native GUI application.

## Current Assessment

Jackshaft is one of the strongest candidates found so far.

Scores from the quick screen:

| Dimension | Score | Notes |
| --- | ---: | --- |
| Vibe | 8.5/10 | Distinctive old-machine feel. |
| Product fit | 8/10 | Strong intermediary/power-transfer metaphor. |
| Software distinctiveness | 8/10 | No obvious exact-match software product found. |
| Searchability | 6/10 | Mechanical search noise is real. |
| Quick legal comfort | 7.5/10 | Cleaner than other candidates, but not formally cleared. |
| Overall | 8/10 | Serious shortlist candidate. |

## Recommended Next Steps

Before committing to a rename:

1. Run a formal trademark clearance search for **JACKSHAFT** in software, downloadable applications, SaaS, developer tools, AI, and computer services classes.
2. Check domain options such as `jackshaft.dev`, `jackshaft.app`, `jackshaft.ai`, and `getjackshaft.com`.
3. Check GitHub organization and package availability for the final distribution names.
4. Decide whether the binary should be `jackshaft`, `jackshaft-ai`, or another package-safe variant.
5. Draft a one-line positioning tagline so the name has context on first contact.

## Recommendation

Keep **Jackshaft** on the shortlist and treat it as the current leading candidate in the mechanical, old-shop naming direction.

It is cleaner than Gort, Flywheel, Sprocket, and Conrod; more serious than Goober; and more distinctive than literal names like ModelPort or LocalRelay.

