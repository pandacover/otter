# Sessions

The Svelte client uses Tauri IPC. The Rust host maintains local SQLite history, connects to Codex App Server over stdio, and streams updates. Commands, approvals and follow-ups belong to their originating thread. A disconnected turn can end as partial. Check the working tree before repeating a request.

The host inherits the normal Codex home. An existing private profile is left on disk. Existing local transcripts remain readable. The provider may be unable to resume a thread if its native session lives only in another profile.

Drafts are saved per thread. Stashes are shared across the workspace and persist independently of the source thread. On first open, schema version 2 migrates saved prompts and attachments. Back up the data directory before downgrading. Earlier versions cannot open schema version 2.

Messages allow up to 120,000 UTF-16 code units and 100 attachments. The host saves local copies for submission. Individual images have a 10 MiB limit and a message can include up to 80 MiB of images. Other local files can be up to 2 GiB each. Deleting a conversation does not erase attachment copies.

Use **Settings → Threads** for default permissions, follow-up behavior and next-prompt suggestions. **Settings → General** controls close-to-tray behavior. Quitting ends the local session host.
