// Shared dictation state: one recording for the whole window, driven either by the
// microphone button or by the Ctrl+Shift+D hotkey.
//
// The state lives here rather than inside VoiceButton because both entry points
// must mean the same thing. With a copy per component the hotkey could start a
// recording the button believes is not running, and the second press would ask the
// backend to stop something it never started.
//
// There is at most one recording by design — the backend rejects a second start,
// and dictating into two places at once has no meaning anyway.

import { api } from "./api/tauri";

class VoiceRecorder {
  /// Whether voice input can run at all: model plus sidecar.
  available = $state(false);
  recording = $state(false);
  /// True while the backend is starting or transcribing — the slow half.
  busy = $state(false);
  error: string | null = $state(null);

  // Raised by cancel(), so an answer still on its way is recognised as unwanted.
  #cancels = 0;

  /// Only "yes" is remembered: the model may be downloaded later in the same run.
  async ensureChecked() {
    if (this.available) return true;
    this.available = await api.voiceAvailable().catch(() => false);
    return this.available;
  }

  /// Drops the recording, or the text still being recognised. Called when the window
  /// it belongs to goes away: the microphone must not stay on with nothing on screen.
  async cancel() {
    if (!this.recording && !this.busy) return;
    this.#cancels++;
    this.error = null;
    if (!this.recording) return;
    this.recording = false;
    await api.cancelVoiceRecording().catch(() => {});
  }

  /// Starts or stops depending on the current state, returning the recognised text
  /// when a recording has just finished. Returns null in every other case, so the
  /// caller can insert unconditionally.
  async toggle(): Promise<string | null> {
    if (this.busy) return null;
    this.error = null;
    const cancels = this.#cancels;

    if (!this.recording) {
      this.busy = true;
      try {
        await api.startVoiceRecording();
        if (cancels === this.#cancels) this.recording = true;
        else await api.cancelVoiceRecording();
      } catch (e) {
        this.error = String(e);
      } finally {
        this.busy = false;
      }
      return null;
    }

    // Stopping is the slow half: whisper runs over the whole phrase here. The flag
    // is cleared first so the indicator stops pulsing while the text is decoded.
    this.busy = true;
    this.recording = false;
    try {
      const text = await api.stopVoiceRecording();
      return cancels === this.#cancels ? text || null : null;
    } catch (e) {
      this.error = String(e);
      return null;
    } finally {
      this.busy = false;
    }
  }
}

export const voice = new VoiceRecorder();
