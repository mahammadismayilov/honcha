# Copper research

Inspected on October 2, 2026. OpenCopper is an independent implementation of the workflow, not a port of Copper's proprietary code or assets.

## Primary sources

- [Product page](https://shadcn.com/copper): a combination of a to-do list, clipboard, and scratchpad for AI work; double Shift selection capture, copying back to AI apps, local file storage, no account, no sync, no tracking. The original app requires macOS 14+ and Accessibility permission.
- The public 47-second [product demo](https://shadcn.com/copper.mp4): narrow companion window, sections, prompt entry, captured selections, task completion, Markdown, search, merging notes, copying multiple notes as a list, and custom shortcuts.
- [Launch post by @shadcn](https://x.com/shadcn/status/2082519375194763675): July 29, 2026. Describes capturing useful answers and queuing prompts while an AI is responding; works across AI apps, terminals, and browsers. Local and private, no account. Its public thread also exposes the following update posts.
- [File attachments update](https://x.com/shadcn/status/2086517075858628708): August 9, 2026. "Copper now supports file attachments"; the creator describes it as a prompt backlog whose queued work can be routed to agents.
- [Drawing update](https://x.com/shadcn/status/2089361600402657624): August 17, 2026. Freehand drawing, shapes, text, colors, saving to Copper, or copying an image into a prompt composer. Shortcut described as Cmd + right Shift + Shift.

X's public profile and individual posts were accessible after the network restriction was lifted. Unauthenticated X search did not expose results, so this is a review of the visible launch thread and linked updates, not a claim to have searched every historical post.

## Windows translation

OpenCopper uses Rust, GPUI, and direct Win32/UI Automation calls. Default selection capture is Ctrl+Shift+Space, with optional double Shift. Ctrl+Alt+Space and a tray icon bring the companion window back. Selection capture tries UI Automation's TextPattern, then an explicit Ctrl+C with clipboard restoration. Source application titles are stored with captures. Nothing is collected continuously.

The initial sketch editor implements pen, rectangles, ellipses, colors, undo, PNG attachments, and copying PNGs. Text annotations, customizable global key combinations, and the original drawing shortcut are not implemented in v0.1.
