# Unified input protocol

HID keyboard usages replace OS-specific virtual keys in INPUT_KEY. Modifiers use USB HID bit order. `raw` preserves physical key locations; `smart` exchanges Control and GUI/Command across the macOS boundary while preserving Shift and Alt/Option. `map_modifiers` is an involution tested across all 256 modifier masks. Full platform mapping integration is pending.

INPUT_POINTER carries dx/dy, optional normalized absolute [x,y], five-button state mask and [horizontal,vertical] precision wheel. INPUT_TEXT separates `commit_text` from `composing_text`; composition updates never become committed keystrokes. Text is valid Unicode, bounded to 16 KiB and cannot contain NUL. Windows injects committed UTF-16 using KEYEVENTF_UNICODE. It does not render remote IME composition UI.

INPUT_TOUCH includes up to 32 uniquely identified contacts per frame, with down/move/up/cancel and normalized coordinates. INPUT_PEN carries normalized position, pressure 0–1, tilt_x/tilt_y in degrees (-90..90), hover, buttons, eraser and palm_rejection. Nonfinite coordinates and duplicate pointer IDs are rejected. Kotlin derives pen tilt from Android's tilt and orientation axes.

INPUT_RELEASE_ALL resets all owned input state. Reliable control messages wrap unified input in `unified_input` with a focus epoch. The Host validates both the authenticated peer's active epoch and the frame before injecting. Windows currently supports pointer, common HID keyboard usages and committed Unicode; unsupported HID usages and touch/pen injection fail explicitly, and touch/stylus capability flags remain false.

Ctrl+Alt+F12 remains the highest priority Windows native escape. Android recognizes the same physical-key chord. A macOS event tap and Control+Option+F12 wiring are still required before macOS takeover can be enabled.
