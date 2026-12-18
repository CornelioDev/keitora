// SPDX-License-Identifier: MIT OR Apache-2.0

// The extension's service worker, named in manifest.json. Everything it does
// is in src/worker/: it is started here with the real `chrome`, whose type
// the compiler checks against the APIs the worker declares it uses.

import { startWorker } from "./worker/worker";

startWorker(chrome);
