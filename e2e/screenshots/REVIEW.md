# Visual review

Section 12 of `implementation.md`: ten screens, light and dark, at 1440×900 and 390×844, taken
by `e2e/07-screens.spec.ts` (`npm run e2e`). File names: `NN-screen-{desktop|mobile}-{light|dark}.png`.
Each pass opens and inspects all 40 screenshots. The loop ends after two consecutive passes
without findings.

## Pass 1

Findings:

1. **Document (all):** a paragraph right after a list or task list had no top spacing, and a
   heading sat tight on the list below it. `.prose p { margin: 0 }` and
   `.prose ul { margin: … }` overrode the sibling rule `.prose > * + *`.
2. **Share dialog (all):** when a page only inherits access, the inherited "Everyone" entry
   showed an editable level select. The spec says inherited entries are not editable in this
   dialog.
3. **Row panel (all):** the row title appeared twice, in the panel header and as the large
   title.
4. **Row panel (all):** numbers read differently from the grid: "48000" and "4,5" in native
   number inputs, against "48,000" and "4.5" in the grid. The dates also followed the system
   locale rather than the browser language.
5. **Row panel (all):** the native date-picker icon was at full strength and looked foreign to
   the quiet property list.
6. **Row panel (mobile):** the timestamp value ran under the picker icon, and the header title
   wrapped onto two lines.
7. **All mobile screens:** a grey shadow strip showed along the left edge. The closed
   off-canvas sidebar still cast its shadow, and its links could take focus.
8. **Admin users (desktop):** the sidebar's "Workspace" label and the tree sat 2–5 px lower
   than on every other page. The master's "New top-level space" button made the label row
   taller.
9. **Admin users (all):** the "Signed in" status sat 1–2 px below the other cells. On mobile
   it wrapped onto two lines.
10. **Share dialog (mobile):** the "Add a user or group" field was clipped to "Add a user or
    g", and the access text was squeezed into four lines beside the button.

Fixes:

1. `.prose p` and `.prose ul/ol` keep only `margin-bottom: 0`, and headings have no bottom
   margin. Every block now gets the same 8 px from `.prose > * + *`; headings keep 24 px
   above.
2. A level select appears only when the entry is direct and the object has its own settings.
   All other entries show the level as text and are marked "inherited".
3. The header no longer repeats the title; the empty span stays as the flex spacer.
4. Number properties are text inputs with `inputmode` and a pattern. They show the grouped
   value as the grid does and the raw value while editing; commas are ignored when saving. The
   screenshot browser runs with locale `en-US` (the UI is English only).
5. The picker icon has opacity 0.5, rising to 0.9 on hover and focus.
6. Property inputs take the full cell width (`min-width: 0`). Below 640 px the label column
   is 96–120 px.
7. The closed drawer has no shadow and is `visibility: hidden`, delayed until the slide-out
   ends, so it cannot take focus. The shadow appears only while it is open.
8. The label's action button has a −4 px vertical margin, so the label row is equally tall
   with or without it.
9. The status cell is `nowrap` and vertically centred. Below 640 px the "Groups" and "Last
   active" columns are hidden.
10. Below 640 px the share source box wraps its button under the text, and the add row puts
    the search field on its own line.

## Pass 2

Pass 1's fixes are in place: spacing between blocks, the read-only inherited entry, the
single panel title, grouped numbers, no drawer shadow, the same sidebar on every page, and the
status cell.

Findings:

1. **Share dialog (mobile):** the source box still squeezed its text into a narrow column
   beside "Restrict access". The text block had `flex: 1; min-width: 0`, so it shrank
   instead of letting the button wrap.
2. **Row panel (all):** the native date and time inputs showed "15.01.2027" and
   "02.11.2026, 10:30", next to "Jan 15, 2027" in the grid. On Linux, Chromium formats native
   date inputs from the process locale (`LANG`, German on the review machine), not from the
   page or browser-context locale. This is how the screenshots are taken, not the app; in a
   real browser both follow the user's locale.

Fixes:

1. Below 640 px the text block has `flex-basis: calc(100% - icon - gap)`, so "Restrict
   access" wraps under it, aligned with the text.
2. The Playwright browser runs with `--lang=en-US` and `LANG=en_US.UTF-8`, so the native
   inputs match the English UI and the grid ("01/15/2027", "11/02/2026, 10:30 AM").

## Pass 3

Pass 2's fixes are in place: on mobile, "Restrict access" wraps under the text, and the
native date and time inputs read like the grid in English.

Findings:

1. **Slash menu (mobile):** two items were highlighted at once: "Text" (keyboard selection)
   and "Quote" (under the pointer that had tapped the editor). The palette already had one
   highlight that follows a moving pointer; the slash menu used a separate `:hover` style.

Fixes:

1. The slash menu drops the `:hover` background. A pointer that actually moves over an item
   makes it the active item, as in the palette; a pointer resting where the menu opened does
   nothing. Enter and click act on the one highlighted item.

The desktop dark palette frame looked slightly soft in this run (a capture artefact; the CSS
has no blur and animations are disabled for screenshots). It is checked again in the next pass.

## Pass 4

All 40 screenshots inspected after regenerating. Pass 3's fix is in place: the slash menu
highlights only the keyboard selection, on desktop and mobile.

No findings.

Notes:

- The desktop dark palette frame looked soft in the image preview again. A 1:1 crop of the
  palette next to the light variant shows identical sharpness; the softness comes from
  downscaling a dark, low-contrast frame, not from the page.
- Row panel, mobile light: the "Kick-off" field shows its hover background because the
  emulated mouse still rests where the grid row was tapped. This is the intended hover style
  under a mouse pointer; a touch device has no resting pointer.
- Avatar colours differ from earlier runs: they are derived from the user id, and the e2e
  database is created fresh for each run.

## Pass 5

All 40 screenshots inspected, taken by a full `npm run e2e` run (10 passed). The workspace
now also holds the pages and tables the other specs create, so the space page, sidebar and
palette are also checked with a longer list: 11 pages, scrolling past the fold on mobile.

No findings.

Passes 4 and 5 are two consecutive passes without findings; the review loop is complete.

## Part 2, phase 3 (small defects)

Four screens were added for the new interface pieces, each in the four variants: the date
picker in a date cell (11), the picker with its time field in a date-time cell (12), the
add-column dialog with a taken name (13), and the share dialog of a restricted page (14).

### Pass 1

Opened: 11 to 14 in desktop light and dark; 06 (row panel) desktop light.

Findings:

- 13, desktop: with the grid scrolled sideways, the header of the frozen "Name" column was
  see-through; "Score" showed under "Name". The frozen header inherited a transparent
  background.

Fixed: the frozen header has the header's own opaque background, also on hover.

### Pass 2

Opened: 13 desktop dark; 11, 12 and 14 mobile.

Findings:

- 11 and 12, mobile: the frozen first column (260 px of a 390 px screen) covered most of
  the cell being edited, and on the hovered row the cells scrolling under it showed through
  its translucent hover background.

Fixed: frozen cells are opaque in every row state; below 700 px the first column is not
frozen, so the other columns have room.

### Pass 3

Opened: 11 and 12 mobile (light, dark), 05 and 13 mobile light, 12 desktop light.

No findings. The calendar popover uses the tokens in both themes (selected day in the accent
colour, today outlined, days of the neighbouring months faint), stays inside the viewport on
the phone, and the field error sits under its field in the danger colour.

### Pass 4

Opened: 11 and 14 desktop dark, 13 mobile dark, 06 mobile light (the row panel, whose date
fields now use the same picker and show the typed format).

No findings. Passes 3 and 4 are two consecutive passes without findings.

## Part 2: the new screens

Screens 20 to 30 (`e2e/20-screens-part2.spec.ts`): channel with a thread open, composer
with the mention menu, direct message, document with an embedded chart and with comments,
ticket page, board, calendar, chart view, file page, inbox, workflow editor (states and
transition matrix). Each in light and dark, at 1440×900 and 390×844. The pictures were
opened after every run; the narrow ones side by side.

### Pass 1

Opened: all eleven desktop light; 20 mobile dark; all narrow light.

Findings:

- 20: in the thread panel the replies sat at the bottom, far from the message they answer.
  The title "Thread" touched the close button.
- 30: a long name in the breadcrumb was cut off in the middle of a letter, without an
  ellipsis (the same rule served every breadcrumb).
- 28: the seeded picture was two pixels wide, so the preview showed a dot.
- 23: the picture did not show the comments, which are part of the screen.
- 26 and 27, narrow: the "…" menu of the view bar dropped to a line of its own.
- 30, narrow: in the transition matrix the select for the right was squeezed down to its
  arrow; the right could not be read.

Fixed: replies follow the first message directly; the panel header has more space; the
breadcrumb label ends in an ellipsis; the test draws a picture of a real size; a second
picture (`23-document-comments`) shows the comments and a second one (`30-workflow-matrix`)
the matrix; the view tabs scroll sideways and the menu stays on their line; the select in
the matrix keeps its width and the matrix scrolls.

### Pass 2

Opened: 26, 27, 30 (matrix) and 20, narrow, light and dark.

Findings:

- 30, narrow: the select in the matrix now ran into the next cell (a minimum width does
  not widen a table cell).

Fixed: the select has a fixed width.

### Pass 3

Opened: narrow, 30 (matrix) light and dark; 21, 22, 24, 25, 28, 29, 23 (both), 30 (states)
dark; 26 light.

No findings. Menus stay inside the screen, the board scrolls sideways with the next column
showing, the inbox wraps titles and keeps the time on the first line, the chart and its
data table fit the width.

### Pass 4

Opened: desktop, 21, 22, 24 to 29 and 23 dark; 20 and 30 (matrix) light; 30 (states) dark.

No findings. Dark uses the tokens throughout (state chips, mention chips, calendar items,
chart axes and bars, unread dots). Passes 3 and 4 are two consecutive passes without
findings.

### One pass over the part-1 screens

Opened: 02, 05, 07, 09 desktop light; 03, 06, 08, 10 desktop dark; narrow 01, 04, 05, 07,
09, 13 dark and 02, 03, 06, 08, 10, 14 light.

No findings. The additions of part 2 sit in the old screens without disturbing them: Inbox
and My tickets in the sidebar, the Pages and Tickets tabs and the five "New …" buttons on a
space, attachments and comments under a document and in the row panel, the type filter in
the palette, the Workflows tab for the administrator.

## Part 3: the changed screens

Screens of `e2e/23-screens-part3.spec.ts`, 1440×900, light and dark: 31 (a new ticket in
the side panel), 32 (a selected embedded view, a selected image), 33 (the three pickers
with nothing to offer), 34 (the message toolbar reached with the keyboard).

### Pass 1

Opened: 31 light, 32 embed light, 32 image dark, 33 rows light.

1. 31: the picture was taken while the panel was still sliding in, so its right part
   (Share, Upload, Send) was outside the window. Not a defect of the screen: the spec now
   waits for the panel to stand still.
2. 32, embedded view: the controls ("Open source", "Remove") floated above the block and
   covered the line of text before it completely.
3. 32, image: the same controls covered the end of the line before the image. (The 2×2
   test picture was replaced by one of a size worth looking at.)

Fixed 2 and 3: the controls sit in the selected block's own top right corner, where they
cover nothing but the block (for an embedded view its "Open" link, which the controls
repeat).

### Pass 2

Opened: 31 dark, 32 image light, 32 embed dark, 33 people dark, 33 files light, 34 light.

4. 32, embedded view: the controls stood in the top left corner, over the view's name.
   They were measured before they had their own width. Fixed: the width is set from the
   start, they stand at the right.

No other findings. 31: the panel is complete, the title field shows its placeholder and
holds the focus. 33: "No matching people", "No rows in *Customers …* yet" with the table's
name in italics, "No files yet" under "Upload a file…"; muted text on the popover surface
in both themes. 34: the toolbar is visible with the focus ring on "Make a ticket", the
message has its hover background.

### Pass 3

Opened: 32 embed light and dark, 32 image dark.

No findings. The outline of the selected block uses the accent token in both themes; the
controls stand inside the block at the top right, on the elevated surface with its shadow.

### Pass 4 (after the first complete run of `scripts/verify.sh`)

5. 32, embedded view: in the corner the controls covered the view's own "Open" link, and
   an older end-to-end test that clicks it right after embedding failed. Fixed: for an
   embedded view the controls stand below its head, at the right, where its content
   leaves room; for an image they stay in the corner.

Opened: 32 embed light. No findings: head and "Open" free, controls on the right under it.

## Part 4: schema v2, tags, templates

The screens that part 4 added or changed are photographed by their own end-to-end tests
when `SHOTS` names a folder, in the light theme and, with `E2E_DARK=1`, in the dark one:

```
SHOTS=/tmp/shots/light npx playwright test e2e/24-schema-v2.spec.ts e2e/25-tags.spec.ts e2e/26-templates.spec.ts
SHOTS=/tmp/shots/dark E2E_DARK=1 npx playwright test e2e/24-schema-v2.spec.ts e2e/25-tags.spec.ts e2e/26-templates.spec.ts
```

Sixteen screens in each theme: the dialogs for a select column and a relation with several
targets, the open select cell, the options editor, the relation picker with its chips, the
row page with a relation list, a board and a chart grouped by a select column, the
reordered tree, the tag picker, the tag page, a board filtered by a tag, the template
gallery, the templates page, "Save as template" and a template's own page.

### Pass 1

Opened: template gallery light and dark, tag picker light and dark, tag page dark, "Save as
template" light, template page dark, templates page light.

1. Template gallery and "Save as template": the page showed through the dialog. The picture
   was taken while the dialog was still fading in. Not a defect of the screen; the tests now
   wait for running animations before they take a picture.
2. Tag picker, "Create": a long name was cut off in the middle of a letter, while the space
   next to it ended in an ellipsis. Fixed: the name ends in an ellipsis too.
3. Template page: the "Save" button stood directly under the hint of the description.
   Fixed: it has the distance of a form field.

### Pass 2

Opened: template gallery dark, tag picker light, open select cell light, options editor
dark.

4. Options editor: the first option stood directly under the explanation. Fixed: the
   explanation has the bottom margin of a dialog hint.

No other findings. Gallery: opaque, three cards in a row with the outline of what a copy
contains, "Use this template" at the foot of each card, the footer with "All templates"
stays in place while the cards scroll. Select cell: "Empty" with the check mark, the
options as chips in their colours.

### Pass 3

Opened: options editor light, tag picker light, relation picker light, board grouped by a
select column dark, template page light, board filtered by a tag light, row page with a
relation list dark, reordered tree dark.

No findings. Options editor: hint, rows, swatches with the selected one ringed, the refusal
to remove an option in use as a toast. Relation picker: chips in the chosen order above the
search, check marks in the list, "Drag the chips to reorder". Board: column heads are the
options' chips in both themes, cards in the dragged order. Filtered board: the filter line
names the tag, the card carries its chip. Tree and page list show the same dragged order.
