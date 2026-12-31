// SPDX-License-Identifier: MIT OR Apache-2.0

// The worker's connection to the native messaging host (T-4.1), which relays
// keitora-ipc to the service. It keeps one port open, reconnects when the host
// goes away, and matches each response to the request it answers.
//
// While a native port is open, Chrome keeps the service worker running, so
// the timers here are not cut short by the worker going to sleep.

import type { NativePort, WorkerApi } from "./api";
import {
  type Payload,
  type RequestPayload,
  parseFrame,
  request,
} from "./protocol";

/** The native messaging host's name, as its manifest declares it. */
export const HOST_NAME = "io.github.corneliodev.keitora";

/** How long after losing the host the worker first tries again. */
export const FIRST_RETRY_MS = 500;

/** The longest wait between two attempts; each failure doubles the wait. */
export const MAX_RETRY_MS = 5_000;

/**
 * How long a request waits for its answer. The host drops a service frame
 * over 8 MiB without a word, so an answer may never come.
 */
export const REQUEST_TIMEOUT_MS = 20_000;

type Timer = ReturnType<typeof setTimeout>;

/** What the connection tells its owner. */
export interface ConnectionHandlers {
  /** A port was opened: the moment to subscribe and read the state again. */
  connected(): void;
  /** The port was lost, or could not be opened; a retry is scheduled. */
  lost(): void;
  /** The host sent an event. */
  event(payload: Payload): void;
}

interface Pending {
  timer: Timer;
  settle: (payload: Payload | null) => void;
}

/** One native messaging port at a time, reopened whenever it closes. */
export class HostConnection {
  private port: NativePort | null = null;
  private retryTimer: Timer | null = null;
  private retryMs = FIRST_RETRY_MS;
  private nextId = 1;
  private readonly pending = new Map<string, Pending>();

  constructor(
    private readonly runtime: WorkerApi["runtime"],
    private readonly handlers: ConnectionHandlers,
  ) {}

  /** Whether a port to the host is open. */
  get connected(): boolean {
    return this.port !== null;
  }

  /** Connects, unless a port is open or an attempt is already scheduled. */
  ensureConnected(): void {
    if (this.port === null && this.retryTimer === null) {
      this.connect();
    }
  }

  /**
   * Connects at once if no port is open, instead of waiting for the retry
   * that is scheduled. If this attempt fails too, the next wait is as long as
   * it would have been after that retry.
   */
  connectNow(): void {
    if (this.port !== null) {
      return;
    }
    if (this.retryTimer !== null) {
      clearTimeout(this.retryTimer);
      this.retryTimer = null;
    }
    this.connect();
  }

  /**
   * Sends a request and resolves with the payload of its answer, or with
   * `null` if it could not be sent, the host went away first, or no answer
   * came within {@link REQUEST_TIMEOUT_MS}. An answer that comes after that
   * is ignored, like one to a request that was never sent. It never rejects.
   */
  request(payload: RequestPayload): Promise<Payload | null> {
    const port = this.port;
    if (port === null) {
      return Promise.resolve(null);
    }
    const id = `req-${String(this.nextId)}`;
    this.nextId += 1;
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        this.settle(id, null);
      }, REQUEST_TIMEOUT_MS);
      this.pending.set(id, { timer, settle: resolve });
      try {
        port.postMessage(request(id, payload));
      } catch {
        this.settle(id, null);
      }
    });
  }

  private connect(): void {
    let port: NativePort;
    try {
      port = this.runtime.connectNative(HOST_NAME);
    } catch {
      this.scheduleRetry();
      this.handlers.lost();
      return;
    }
    this.port = port;
    port.onMessage.addListener((message) => {
      if (this.port === port) {
        this.receive(message);
      }
    });
    port.onDisconnect.addListener(() => {
      // Reading `lastError` tells Chrome the error was seen, so it does not
      // log it as unchecked. Why the host left changes nothing here.
      void this.runtime.lastError;
      if (this.port === port) {
        this.lost();
      }
    });
    this.handlers.connected();
  }

  private receive(message: unknown): void {
    const frame = parseFrame(message);
    if (frame === null) {
      return;
    }
    // The host speaks the protocol: the next time it goes away, try again
    // soon.
    this.retryMs = FIRST_RETRY_MS;
    if (frame.kind === "response") {
      this.settle(frame.id, frame.payload);
    } else {
      this.handlers.event(frame.payload);
    }
  }

  /** Ends a pending request, once; unknown or finished ids do nothing. */
  private settle(id: string, payload: Payload | null): void {
    const pending = this.pending.get(id);
    if (pending === undefined) {
      return;
    }
    this.pending.delete(id);
    clearTimeout(pending.timer);
    pending.settle(payload);
  }

  private lost(): void {
    this.port = null;
    for (const id of [...this.pending.keys()]) {
      this.settle(id, null);
    }
    this.scheduleRetry();
    this.handlers.lost();
  }

  private scheduleRetry(): void {
    const wait = this.retryMs;
    this.retryMs = Math.min(this.retryMs * 2, MAX_RETRY_MS);
    this.retryTimer = setTimeout(() => {
      this.retryTimer = null;
      this.connect();
    }, wait);
  }
}
