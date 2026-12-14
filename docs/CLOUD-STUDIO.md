# Cloud studio: plan (not built)

Status: **plan only.** Nothing here is built. Stage 3 is paused (D31).
Written 14 Dec 2026.

The goal is ultra-photorealistic films. The phone keeps the story and
the editing, and a paid cloud service makes the pictures and the moving
clips. Everything starts from the person's own API key and runs only
after they agree to a price.

## 1. This changes a core rule: the owner decides

StoryFilm's rule today is: *stories, pictures, audio and films never
leave the phone* (CLAUDE.md, `ci/check-network-rule.py`). Cloud studio
sends the story text and the pictures to a company's servers. It cannot
be built without changing that rule. The plan below keeps the change as
small as possible:

- Cloud studio is **off** until it is switched on in Settings, and each
  film says plainly before anything is sent: "This film's story and
  pictures will be sent to <provider>."
- Only what the person typed and the pictures the cloud made go up.
  **Gallery photos never go up.** Most are real family photos, often of
  children; the providers' rules on real people are strict (§6).
- The phone-only film (what exists today) stays the default and keeps
  working with no key and no internet.
- The network check in CI keeps network calls inside two places: the
  model downloader and one new `cloud` module. That module may call
  only the chosen provider's API host.

## 2. Who does what

| Step | Where | What the person does |
|---|---|---|
| 1. Story | Phone | Types or pastes the chapter, picks the language. |
| 2. Shot list | Cloud (text model) | Reads it; changes shots, order, length. |
| 3. Characters | Cloud (pictures) | Approves one reference portrait per main character (front and side). Every later picture uses these, so faces stay the same. |
| 4. Storyboard | Cloud (pictures) | Approves each picture, or asks for another try (each try shows its price). |
| 5. Clips | Cloud (video) | Only approved pictures become 5 s clips. Approves each, or tries again. |
| 6. Narration | Phone | Voice from stage 3 (paused), or none. |
| 7. Captions | Phone | As today (Malayalam, Hindi, English). |
| 8. Editing | Phone | Order, trim, clip or still per shot, cross-fades; the final MP4 is made on the phone. |

Nothing is generated without the person tapping a button that shows the
price first. Approved pictures and clips are saved on the phone right
away, so a lost connection never loses paid work.

## 3. Cost before generating, and a limit

- The app ships a small price table (per picture and per second of
  video, per model). Before each step it shows "About $X for N pictures"
  or "About $Y for N clips". A try again shows its own price.
- **Limits the person sets:** per film (default $10) and per month
  (default $20). Before every request the app adds the request's price
  to what it has spent; if that would pass a limit, it stops and asks.
- Spending is counted on the phone from what was actually asked for.
  **Blocked requests count too:** Runway charges for requests its safety
  check stops (§6).
- The app also suggests setting a spending cap in the provider's own
  billing page, as a second guard that works even if the app is wrong.
- Prices change. The table carries a date, and the cost screen says
  "prices checked on <date>".

## 4. The API key

- Entered in the app (Settings → Cloud studio → Paste key). Never typed
  into a chat or a file.
- Stored only on the phone, encrypted with a key held by Android
  Keystore (hardware-backed where the phone has it). Never in the APK,
  in GitHub, in logs, in Copy results, in crash reports or in backups
  (left out of Android backup).
- Sent only to the provider's API host, over HTTPS.
- Settings shows the last 4 characters, plus "Test key" (a free call
  where the provider has one) and "Delete key".
- CI: a check fails the build if anything that looks like an API key
  appears in the repository, and a test checks that the key never
  appears in logs or Copy results.

## 5. Three providers compared

OpenAI was left out: its Sora video API was shut down on 24 Sep 2026
with no replacement, so it can no longer make clips.

Prices are in US dollars and come from web search on 14 Dec 2026. The
providers' own pages could not be opened from the build machine, so
**every price must be checked on the provider's page before building.**

| | Google (Gemini API) | Runway API | fal.ai (many models, one key) |
|---|---|---|---|
| Pictures | Nano Banana Pro: $0.134 a picture (1K/2K) | gen4_image: $0.05 (720p) / $0.08 (1080p); turbo $0.02 | Nano Banana Pro, Seedream, FLUX Kontext and others: check prices |
| Same character each time | Reference pictures with the request | Reference pictures (gen4_image) | Depends on the model (Nano Banana Pro, Kling references) |
| Clips | Veo 3.1: $0.40/s (Fast $0.10/s, Lite $0.05/s at 720p), sound included | gen4_turbo $0.05/s, gen4.5 $0.12/s; also some outside models | Kling 2.6 Pro $0.07/s (no sound), Kling O3 $0.084/s; Veo 3.1 also offered |
| Shot list (text) | Yes (Gemini) | No text model | Check |
| One film: 12 shots, 2 tries a picture, 12 × 5 s clips | About $9 (Fast) to $27 (Standard) | About $5 (turbo) to $9 (gen4.5) | About $8 (Kling) |
| Quality | Top tier; best sound | Top tier | Kling is top tier for real people moving |
| **Children** | **Blocked for clips.** Turning a picture into a clip allows adults only (`allow_adult`), everywhere. The Gemini API terms also need users aged 18+ and forbid apps "directed towards or likely to be accessed by" under-18s. | Bans sexual content involving minors (permanent ban, reported to NCMEC). Whether ordinary, non-sexual children are allowed is not clear in what I could read: **check the current Usage Policy.** Blocked requests are still charged, and many blocks can suspend the account. | Each model brings its own rules. Kling's guidelines ban abuse, exploitation and sexualised use of minors (under 18); ordinary scenes are not banned in the text I found. fal's own policy: **not checked: read it.** |

**What this means for StoryFilm:** many chapters have children in them
(Ammu running home in the rain). With Google, those shots could get
pictures but never move, and the 18+ terms may not suit a story app
families use. Runway and Kling look possible for ordinary scenes with
children, but their exact rules must be read first.

**Recommendation:** before building, run a small paid test (about $3)
on **fal.ai** (Kling clips, Nano Banana Pro pictures) and on
**Runway**. Use the same 3 shots, one of them with a child: do the
pictures look real, does the character stay the same, does the child
shot go through? Then pick one provider for version 1. Add a second
only if it is clearly needed.

## 6. Safety rules in the app (whichever provider)

- No gallery photos go up (§1). Characters are made up from words.
- Prompts for child characters are kept plain: no swimwear, bedtime
  or bath scenes, nothing romantic. The app checks before sending, so
  blocked (and charged) requests stay rare.
- If the provider blocks a request, the app says so in plain words and
  counts the cost. It never retries automatically.
- Nothing is shared by the app; films stay on the phone unless the
  person shares them.

## 7. Build order (when the owner says go)

1. Rule change approved by the owner; Settings switch; key storage;
   key-leak checks in CI.
2. Price table, estimate screen, limits, spend log (testable with fake
   prices, no network).
3. One provider: shot list, character sheet, storyboard (pictures only).
4. Clips from approved pictures.
5. Editing on the phone: order, trim, clips and stills mixed, final MP4.
6. Narration when stage 3 resumes.

Every step can be tested on the build machine with a fake provider. Only
steps 3–4 need a real key, and the owner runs those on the phone.

## Sources (found by web search, 14 Dec 2026)

- Google: [Gemini API pricing](https://ai.google.dev/gemini-api/docs/pricing),
  [Veo docs (person generation, regions)](https://ai.google.dev/gemini-api/docs/veo),
  [Gemini API additional terms](https://aistudio.google.com/docs/terms),
  Veo prices as reported by [benchlm.ai](https://benchlm.ai/media-pricing/veo)
  and [magichour.ai](https://magichour.ai/blog/veo-3-pricing).
- Runway: [API pricing](https://docs.dev.runwayml.com/guides/pricing/),
  [moderation and charges](https://docs.dev.runwayml.com/api-details/moderation/),
  [child safety](https://runway.com/news/safety/our-approach-to-child-safety).
- fal.ai / Kling: [Kling 2.6 Pro](https://fal.ai/models/fal-ai/kling-video/v2.6/pro/image-to-video),
  [Kling O3](https://fal.ai/models/fal-ai/kling-video/o3/standard/image-to-video),
  [Kling community guidelines](https://kling.ai/docs/community-policy).
- OpenAI Sora API shutdown: [techjacksolutions.com](https://techjacksolutions.com/ai-brief/openai-videos-api-sora-2-deprecated-september-2026/),
  [aistackcurrent.com](https://www.aistackcurrent.com/news/openai-sora-api-shutdown/).
