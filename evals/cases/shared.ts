import path from 'node:path';

export const HIDDEN_DIR = path.join(import.meta.dir, 'hidden');
export const CLOSING = 'Add or update tests where it makes sense, and make sure the relevant checks pass.';

export const hidden = (file: string) => path.join(HIDDEN_DIR, file);

// The end-to-end tests need the clankers-mock-acp binary, which run copies don't build; without it one waits forever.
// The recorded results used this exact wording, so changing it makes new runs incomparable.
export const RUST_NOTE =
  "Don't run the whole backend suite, one of its end-to-end tests hangs on this machine; run the tests you need by name, e.g. `cargo test --manifest-path backend/Cargo.toml --bin clankers-backend <filter>`.";
