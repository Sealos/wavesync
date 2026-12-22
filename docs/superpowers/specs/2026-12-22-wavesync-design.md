# Wavesync design

Status: approved in chat, 2026-12-22.

## Intent
A private meeting recorder for one person on one Mac, built from a copy (not a fork) of
[Anarlog](https://github.com/fastrepl/anarlog) `cff3724a82723568f7f844eae2932db172a17ad1`, MIT licensed.

## Goals
- Copy only the Mac app and the crates it needs. No upstream git history. The upstream `LICENSE` stays.
- Named Wavesync, with its own icon, bundle identifier, keychain service and data folder.
- Keep: call detection, audio recording, live transcript, notes, summaries, search, calendar, export.
- Remove: sign-in, plans, teams, sharing, cloud sync, analytics, crash reports, auto-updater.
- Paid features that work locally are unlocked (template editing, for example).
- Transcription is on-device by default. Audio and text leave the Mac only through a provider key or
  online service the user connects.

## Non-goals
Video recording, Windows/Linux, phone apps, website, servers, a new interface.

## Anti-goals
- Any request to Anarlog's servers that the user did not start.
- Reading or writing a real Anarlog install's data.
- A build that can replace itself with an upstream release.

## Approaches
1. **Trim the full app in checked steps (chosen).** Keeps mature recording and recovery code; leaves a large codebase.
2. New small app over the recording crates. Much smaller, but needs a new interface and loses recovery/editor work.
3. Rename and hide only. Fast, but leaves cloud code able to run.

## Builder's calls
- `enterprise/` (commercial license) is never copied.
- Internal crate and module names keep upstream's names, so later upstream fixes can be ported by hand.
- On-device model files still download from upstream's model host, only when the user picks a model.
- Google/Outlook calendar went through Anarlog's servers, so calendar means Apple Calendar.
