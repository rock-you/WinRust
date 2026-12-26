# Comment moderation

Used by [`comment-moderation.yml`](../workflows/comment-moderation.yml). Copied from
[arrrtii/github-comment-mod](https://github.com/arrrtii/github-comment-mod) v1.0.0 (`3e4db6d`, MIT, see `LICENSE`).
It is a copy, not `uses:`, so nobody can change what runs here without a pull request.

Changes made here:

- A path copied from a file's Properties window, Arabic or Hebrew direction marks, Russian or Greek words joined to
  English ones (`PR-а`, `C:\Users\Тест`) and ordinary inline code no longer count as disguise.
- Text that contains the tool's own notice marker is no longer skipped: anyone could paste it.
- Issues are never locked, and are closed only from a score of 90. An edited comment or issue is not warned about twice.

Tests: `node --test tests/moderation/*.test.mjs`
