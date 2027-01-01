# 5. Projects are readable folders

**Status:** accepted, December 2026

**Decision:** a project is a `.freeq` folder with versioned JSON, audio files, opaque plugin state, a crash journal and a disposable cache.

**Why:** people can inspect, back up and version their work with ordinary tools, and other software can read it. A crash loses at most the edit in progress.

**Alternatives:** a single binary file is easier to email but opaque and riskier to update in place. A database is robust but gives unreadable differences in Git.

**Cost:** a folder is awkward to share, so "collect and save" (M3) will also produce a single archive.
