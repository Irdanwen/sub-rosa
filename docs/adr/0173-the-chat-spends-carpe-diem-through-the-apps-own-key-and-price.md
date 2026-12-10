---
status: accepted
date: 2026-12-10
---

# ADR-0173: The chat spends Carpe Diem through the app's own key and price

Extends the desktop agent's media toolset (`june_media`, the FORK_NOTES entry
of 2026-07-05), [ADR-0077](0077-a-cloned-voice-keeps-its-sample-and-remints-its-handle.md)
(a cloned voice), [ADR-0083](0083-a-temporary-chat-is-an-ordinary-chat-every-exit-refuses.md)
(a temporary chat saves nothing) and the **generation proposal** of custom
assistants (CONTEXT.md; the rule [ADR-0120](0120-the-assistant-proposes-workflows-and-never-runs-them.md)
applies to workflows: the assistant proposes, the person runs). No migration.

## Context

A person wants the chat to do what Carpe Diem sells: retouch a picture or
compose two or three into one, enlarge it, read a text aloud (in their own
voice if they made one), transcribe a clip, say what something costs and what
is left. The desktop agent could generate an image, a clip and a track; the
phone's general chat could do nothing with media, and only custom assistants
could propose a generation.

Carpe Diem hosts its own MCP server with all of this. The probe of
2026-12-05 (`_pilot/fin/chat-md/d5-sondage.md`) showed it accepts only an
OAuth access token from Carpe Diem's account server: adding it means a second
sign-in, a second key with its own daily cap, spending on the credits rail
only, outside the rail the person chose in Settings. The user's `cdm_` key
cannot be exchanged for that token.

The alternatives were: add the hosted server as a default connector (second
key, second sign-in, a rail the person did not choose); give the agent a
key-holding CLI (the jail cannot read the keychain, and a key in the agent's
reach is a key the agent can leak); or extend the app's own tools, which
already reach Carpe Diem through the loopback proxy with the keychain's key.

## Decision

1. **The chat's Carpe Diem set is the app's own.** The desktop's `june_media`
   server keeps its name and gains `edit_image` (one to three sources; two or
   three is the multi-image route), `upscale_image`, `make_speech`,
   `transcribe_audio`, `quote_media` and `media_balance`; `check_media` covers
   image, video, music and voice; `estimate_image_refine` stays one version as
   an alias of `quote_media` with `kind=refine`. Everything goes through the
   app's loopback proxy: one key (the keychain's), the rail chosen in
   Settings, the protected-mode guard, results filed in the gallery. The
   hosted server is not added by default.
2. **One price, computed by the app.** `carpe_diem::chat_media::quote` prices
   a request from the catalog the Studio reads (the operator's flat credits,
   else Venice's rate times today's multiplier, the rules of
   `estimateCostCredits`), a video from the operator's free `/video/quote`, a
   transcription from the clip's decoded length. The desktop tools and the
   phone's proposal cards read the same figure. It is rounded up, never down.
3. **No spend without a named price.** Every paid tool added here refuses to
   start unless `max_credits` covers the quote, and answers
   `needs_agreement` with the price instead: the price is shown before
   anything leaves, and the person's agreement is a number the agent must
   carry. The app checks it itself: every paid request these tools add
   leaves through a gate in Rust (`/v1/media/paid` for a retouch, a
   composition, an enlargement or a queued voice; `speech`; `transcribe`)
   that prices it again and sends nothing above the ceiling. A request the
   provider refused is reported, never sent again by the tool.
4. **Inputs are the person's.** A source is an absolute local path (read by
   the script, within what the session may read) or a gallery file name (read
   by the app, confined to the gallery). Links, `data:` and `file:` URIs are
   refused before any spend, as are network shares and pictures under
   256 px a side or over 5 MB (a gallery file is sized before it is read). No key, handle or operator URL reaches the agent: a cloned voice is
   resolved to its handle in Rust, reminted once when the operator forgot it,
   and only for a voice whose row carries the person's consent and was made
   for the model asked.
5. **The balance is read, never moved.** `media_balance` gives the available
   credits and the rail in use, and leaves out the operator's suggestion to
   switch rails. Its description tells the agent never to suggest a switch or
   a top-up.
6. **The phone proposes the same set.** The general chat is offered
   `propose_media`, `quote_media` and `media_balance` (a scheduled run only
   what its assignment allows). A proposal from the general chat takes
   gallery file names as sources (one to three for an edit, one for an
   enlargement), may name the person's own voice, and is priced by the same
   quote; it stays an `assistant_media` row the person launches, a queued one
   a `media_jobs` row (ADR-0018). A custom assistant keeps its references and
   its permissions.
7. **Where the routes live.** The app answers `/v1/media/quote`, `balance`,
   `speech`, `transcribe`, `voices` and `gallery` from `chat_media`, reached
   through the proxy's last route (`personal_data::proxy_route`) while the
   1.98.0 work held `hermes_bridge.rs`. They are media routes, so the 48 MiB
   media body cap applies.

## Consequences

- The person pays for what the chat makes from the balance and on the rail
  they chose, with one key; revoking it in Settings stops the chat too.
- A tool call costs one extra free round trip (the quote) before it spends.
- An agent that misreads the price cannot overspend it: the ceiling it names
  is checked against the app's own figure. The ceiling is still the agent's
  word, not the person's: an agent steered by a hostile page or file could
  name a price nobody agreed to. What bounds that case is what bounded it
  before (the price stated in the conversation, the balance, the key's own
  daily cap at Carpe Diem), not this decision. A confirmation the person
  gives in the app's own interface, as the phone's Generate button is, would
  close it on the desktop too, and is the obvious next step.
- A temporary chat refuses the new tools that save into the gallery
  (`edit_image`, `upscale_image`, `make_speech`) like the others;
  `transcribe_audio`, `quote_media` and `media_balance` save nothing.
- The hosted server stays an option for later, worth offering only if Carpe
  Diem accepts the user's key, for example through a token exchange
  (RFC 8693) on its account server.
- After the 1.98.0 merge the routes may move into the proxy's own match in
  `hermes_bridge.rs`, and the SOUL states the spending rule beside the tools'
  descriptions; both are follow-ups of this decision, not changes to it.
