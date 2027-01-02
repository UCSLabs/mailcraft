# Theme files

> **Status:** current · **Written:** 2026-12-25 · **Last updated:** 2026-12-25 · **Change:** minor

A theme is a small file of colors. Choose one in **File › Options › General › Interface theme**:
MailCraft comes with Warm Light, Slate, Parchment, Harbour, Forest, Sandstone and Ocean, and **Import Theme…** adds your own. **Export
Theme…** saves the one in use. **Create Theme…** makes a theme in the app:
name it, choose light or dark, and set the window, panel, surface, ribbon and accent colors, with one
picker for the swatch you press or by typing a code. A live picture shows the result, and a color that
couldn't be read on, or a name MailCraft's own themes have, is said before you save. A theme of yours
with the same name is only replaced by the button that says **Replace Theme**.

No file is needed just to pick a color. Under the themes, **Accent** sets your own, and **Show the
accent color on the title bar** puts it on the title bar and the row of tabs, in any theme and in
place of a theme's `titleBar`. Parchment, Harbour, Forest, Sandstone and Ocean have an accent of their
own; **Use my accent color instead of the theme's** shows yours there too. Both choices are the
window's: they aren't part of a theme, and an exported theme doesn't carry them.

```json
{
  "mailcraftTheme": 1,
  "name": "Evening",
  "base": "dark",
  "colors": {
    "window": "#262B33",
    "surface": "#333A45",
    "accent": "#E0A458"
  }
}
```

| Field | What it is |
|---|---|
| `mailcraftTheme` | the version of the format: `1` |
| `name` | 1 to 40 characters. A file with the name of a theme that is there, yours or MailCraft's, is added under another name, such as "Dusk 2"; if it is the same theme, nothing is added and the one you have is used |
| `base` | `light` or `dark`: what the theme starts from |
| `colors` | any of the colors below, each written `#RRGGBB`. One that is left out comes from the base or is worked out from the others |

| Color | Where it shows |
|---|---|
| `window` | the module bar, the status bar and between the panes |
| `titleBar` | the title bar and the row of tabs; the words on them are black or white, whichever reads |
| `panel` | the folder pane. Without it, `window` is used |
| `surface` | the message list, the reading pane and the calendar |
| `ribbon` | the ribbon and the menus. Without it, `surface` is used |
| `text`, `textDim` | text, and quieter text |
| `border` | the lines round things |
| `accent` | what is chosen, unread or in view. Without it, your own accent is used |
| `selection`, `flagged` | a selected and a flagged message |

## Always readable

`window`, `panel`, `surface` and `ribbon` are drawn as the theme has them, and must suit its base:
a dark theme's are dark (a relative luminance of at most 0.09, about `#545454`), a light one's light
(at least 0.45, about `#B3B3B3`). A theme with another is refused. Everything else is moved, only as
far as it has to be, until it has the contrast MailCraft's own themes have: 4.5:1 for text, 3:1 for
icons and the outlines of fields. **High contrast** stands before a theme: the window then has the
high-contrast greys, a plain title bar, and only the theme's accent (or yours, if you chose that).

## What a theme can't do

A theme file is treated as coming from a stranger. It is at most 16 KB and holds the fields above and
nothing else; a file with any other field is refused whole. It has no place for a path, a web address,
a font, a picture or anything that runs, so choosing a theme never opens, fetches or starts anything.
What is imported is kept in MailCraft's settings, at most 50 themes; the file isn't read again.

Scripts and agents: `ui.themes`, `ui.useTheme`, `ui.importTheme`, `ui.exportTheme` and
`ui.removeTheme` ([control protocol](control-protocol.md#the-windows-own-commands)) take and answer a
theme's contents, never a path.

## Revision history

| Date | Change | What changed |
|---|---|---|
