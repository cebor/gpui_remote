# gpui_remote

The words used for driving a GPUI app headless through its control channel.

## Language

**Host**:
The headless process that runs the app, draws it offscreen and answers the control channel.
_Avoid_: server

**Request**:
One control line sent to the **Host**: a command with its arguments, optionally addressed to a window with `@N`.
_Avoid_: message

**Reply**:
What the **Host** answers to one **Request**: `ok` or `err` with a reason, then payload lines.
_Avoid_: response

**Process command**:
A **Request** about the whole process, such as `info`, `clip` or `quit`; it needs no window.
_Avoid_: global command

**Window command**:
A **Request** that needs a window's state or its rendering, such as `size`, `screenshot` or `resize`.
_Avoid_: window action

**Interaction**:
A **Request** that acts on or reads a window's widgets: pointer, keys, typing, file drops and **Target** lookups.
_Avoid_: input command

**Plan**:
What an **Interaction** does to its window: the input events, their pacing, the modifiers held afterwards and the **Reply**.
_Avoid_: script

**Widget inventory**:
The elements a window's accessibility tree reports (an id and a role), in tree order, with their bounds, ids, texts and focus.
_Avoid_: widget tree

**Target**:
What addresses a widget in the **Widget inventory**: an id, an exact text or a contained text.
_Avoid_: selector

**Wait**:
A **Request** answered later rather than at once: until the app is idle, until a **Target** appears, or until it is gone.
_Avoid_: poll

**Recorder**:
The one running video recording of a window: frames captured by the **Host**, encoded by ffmpeg.
_Avoid_: recording service

**Command catalogue**:
The built-in commands, each with its synopsis, summary and options, as `help`, the parser and `ctl` know them.
_Avoid_: usage table
