// SPDX-License-Identifier: MIT OR Apache-2.0

// The badge on the extension's icon (T-6.16): the minutes left in the phase
// while a session runs, and nothing when there is none or the worker cannot
// tell. It is only a display: a badge that cannot be set changes nothing else.

import { remainingAt } from "../block-page/block-state";
import type { SessionStatus, SessionView } from "../popup/session-state";

import type { WorkerApi } from "./api";

const MINUTE_MS = 60_000;

/**
 * The badge's colours, from the design tokens (docs/ui-stack.md): `--primary`
 * in a focus, `--break` in a break, and the dark theme's `--muted-foreground`
 * while paused. The text is dark on all of them, for at least 4.5:1
 * (badge.spec.ts).
 */
export const BADGE_COLORS = {
  focus: "#e5484d",
  break: "#12a594",
  paused: "#a1a1aa",
  text: "#18181b",
} as const;

/**
 * The minutes left at `now`, rounded up and at least 1: a session whose time
 * reached 0 still runs until the service says what comes next.
 */
export function minutesLeft(session: SessionView, now: number): number {
  return Math.max(1, Math.ceil(remainingAt(session, now) / MINUTE_MS));
}

/** The colour behind the minutes of a session. */
function background(session: SessionView): string {
  if (session.paused) {
    return BADGE_COLORS.paused;
  }
  return session.phase === "focus" ? BADGE_COLORS.focus : BADGE_COLORS.break;
}

/** Keeps the badge up to date between one status and the next. */
export class SessionBadge {
  private timer: ReturnType<typeof setTimeout> | null = null;
  /** The background set last, so that it is set once per change. */
  private color: string | null = null;

  /** Clears the badge, which an earlier worker may have left. */
  constructor(private readonly action: WorkerApi["action"]) {
    this.setText("");
    void quietly(() =>
      this.action.setBadgeTextColor({ color: BADGE_COLORS.text }),
    );
  }

  /** Shows the minutes of a session, or nothing for any other status. */
  show(status: SessionStatus): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    if (status.status === "session") {
      this.showSession(status.session);
    } else {
      this.setText("");
    }
  }

  /** Shows the minutes now, and again when they change. */
  private showSession(session: SessionView): void {
    const now = Date.now();
    const minutes = minutesLeft(session, now);
    this.setColor(background(session));
    this.setText(String(minutes));
    if (session.paused || minutes === 1) {
      return;
    }
    const untilChange = remainingAt(session, now) - (minutes - 1) * MINUTE_MS;
    this.timer = setTimeout(() => {
      this.showSession(session);
    }, untilChange);
  }

  private setText(text: string): void {
    void quietly(() => this.action.setBadgeText({ text }));
  }

  private setColor(color: string): void {
    if (color !== this.color) {
      this.color = color;
      void quietly(() => this.action.setBadgeBackgroundColor({ color }));
    }
  }
}

/** Runs a call that may throw or reject, and ignores either. */
async function quietly(call: () => Promise<void>): Promise<void> {
  try {
    await call();
  } catch {
    // The badge stays as it was until the next change.
  }
}
