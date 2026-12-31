//! Giving the store up during long work.
//!
//! Sunbird holds a plugin's store while its code runs. A gateway hook waits
//! 20 ms for it and is then skipped, so a message deleted at that moment is
//! gone and never logged. A sleeping plugin does not hold it.

use super::*;

/// How long work goes on before it pauses, in ms.
const STRETCH_MS: u64 = 5;

/// Pauses long work often enough for hooks to run. It goes by time, not by
/// rows, since what a row costs varies many times over with its size and the
/// machine.
pub(super) struct Pace {
   /// When the store was last given up.
   paused_at: u64,
}

impl Pace {
   pub(super) fn new() -> Pace {
      Pace { paused_at: now() }
   }

   /// Notes a wait on the host, which gave the store up by itself.
   pub(super) fn paused(&mut self) {
      self.paused_at = now();
   }

   /// Pauses if work has gone on long enough. Anything may happen meanwhile,
   /// so the caller has to check that what it is doing is still wanted.
   pub(super) async fn rest(&mut self) {
      // Either way from the last pause, in case the clock is set back.
      if now().abs_diff(self.paused_at) >= STRETCH_MS {
         sleep(1).await;
         self.paused();
      }
   }
}
