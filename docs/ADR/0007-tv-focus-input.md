# ADR-0007: TV focus and input architecture

Status: **accepted**

## Context

The same screens must work with keyboard, mouse, touch, gamepad and TV remote D-pad. Hardcoding
keyboard handling per screen produces inconsistent behaviour and unmaintainable focus code.

## Decision

- `input-focus`-style logic lives in `domain`-adjacent pure code inside `app-core::focus`
  (a dedicated crate can be split out once a second consumer exists):
  - `InputAction { Up, Down, Left, Right, Select, Back, PlayPause, SeekBack, SeekForward,
    VolumeUp, VolumeDown, Fullscreen }`.
  - A `FocusGraph` of focusable ids with explicit directional edges plus a fallback geometric
    resolver; `FocusState` stores current id, a stack for "return focus after details view".
  - Key mapping: arrows/WASD, `Enter`/`Space`, `Escape`/`Backspace`, media keys, gamepad
    D-pad/A/B, remote codes mapped at the platform adapter.
- UI dispatches `InputAction` to the focus state; mouse/touch may set focus directly but must
  not desynchronise it.
- TV layouts scale typography/spacing via a `LayoutMode { Desktop, Touch, Tv }` value derived
  from platform capability, reusing the same components.

## Consequences

- Screens never implement raw key handling; adding a remote code is a mapping change.
- Focus restoration after navigation is testable without a renderer.
