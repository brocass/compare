# Mechanics sheet: Compare (rebuilt from the Beyond Compare 5.2.8 package)

Source program: the archive Compare.tar.gz (Beyond Compare 5.2.8, Linux build).
Evidence used:
- Help pages in the archive (help/*.html), read as text.
- Menu and label strings in the BCompare binary (strings listing).
- Default settings file State-default.xml and bcompare.conf.sample.

Not available in this session: the Ghidra function tools (core_target_open,
native_function_pseudocode, native_strings_find). They are not in the tool catalog,
and searching for them returned nothing. So no function addresses are given below.
Values with no address are cited to a help page or a binary string instead, and
anything not found in either is marked "estimated".

Checked on the installed program (/usr/lib/beyondcompare/BCompare, Beyond Compare 5.2.8):
- The binary is stripped (no symbol names), so function addresses cannot be read
  without the decompiler.
- The help pages say timestamps must differ by more than the "second tolerance", but
  give no number. The 2-second value stays estimated.
- The help pages name "Number of context lines" but give no default. The 3-line value
  stays estimated.
- bcompare.conf.sample holds only admin update and remote-profile switches. It has no
  compare or sync defaults.

## Folder view layout (attachments/picture-1.png; help: dir_columns, dir_filtering_the_view)

- Two side-by-side panes, each with its own path box and an Up button; rows line up
  across both sides (one table, left name/size/modified, status, right name/size/modified).
- Toolbar: Compare, Swap sides, Expand all, Collapse all, view buttons All / Differences /
  Same plus a full list of the nine display filters, Flat view, Always show folders.
- Click a column header to sort; click again to reverse. Folders sort first.
- Folder rows have a + / - button to collapse or expand their contents; double-clicking a
  folder does the same. Double-clicking a file pair opens Text or Hex compare.
- Flat view (ignore folder structure): files are lined up by file name from any subfolder.
  When two files on one side share a name, the second keeps its full relative path.
  Copy and delete use the real path of each file.
- Always show folders: all folders stay visible even when no visible file is inside them.
- Bottom status bar: file count and total size per side, plus the status counts.
- Bottom log panel: one line for each action (comparisons, sync runs, messages).
- The name filter box starts as *.* (all files), as in the picture.
- Tested: a unit test checks flat alignment, collapse and always-show-folders on the sample folders.
- Not from Ghidra: the layout and these toolbar choices come from the picture and help pages only.

## Folder compare (help: dir_how_to_compare, dir_understanding_the_display, viewdir)

- Two folders are shown side by side; files and subfolders are aligned by name.
- Comparison tests: size, timestamp, and contents (byte-by-byte). Size and
  timestamp are quick tests; contents need reading the files
  (help: sessiondirsynccomparison "Quick tests" / "Tests that require reading files").
- Timestamps differ "by more seconds than the second tolerance" to count as
  different (help: sessiondirsynccomparison). Tolerance value: 2 seconds, estimated
  (the number was not found in the binary strings).
- A folder's status comes from the files inside it, not from its own timestamp
  (help: dir_how_to_compare).
- Colors: Black = same, Red = newer or different, Gray = unknown or older,
  Purple = orphan (exists on one side only) (help: dir_understanding_the_display).
- Override quick test results: a matching content comparison makes files Same even
  when timestamps differ. Default: on, estimated (help shows the example, default not stated).
- Default criteria: size on, timestamp on, contents off, estimated.

Status values used: Same, Left newer, Right newer, Different, Left only, Right only.

## Display filters (strings: "Show All", "Show Differences", "Show Same",
"Show Orphans", "Show Left Newer", "Show Right Newer", "Show Differences but No Orphans",
"Left Orphans", help: display_filters, dir_filtering_the_view)

- Show All, Show Differences, Show Differences but No Orphans, Show Same,
  Show Orphans, Show Left Newer, Show Right Newer, Show Left Orphans, Show Right Orphans.
- A folder appears when at least one visible file is inside it (help: dir_filtering_the_view).
- Empty folders are hidden unless "Show All" is on.

## File masks (help: file_masks, sessiondirnamefilter)

- Wildcards: ? one character, * any number, [abc] set, [a-z] range, [!abc] not in set, [[] a literal [.
- Separator ";" between masks. A leading "-" excludes. A trailing "\" means a folder name.
- A mask ending in "." matches names with no extension ("*." matches "README").
- "*.*" matches every name.
- Folder masks are used to exclude folders (include folder masks are not supported in this version).

## Folder sync (help: dir_sync_how_to_sync; strings "Update Left", "Update Right",
"Update Both", "Mirror to Left", "Mirror to Right")

- Update Left: copy newer and orphan files from Right to Left.
- Update Right: copy newer and orphan files from Left to Right.
- Update Both: copy newer and orphan files to the other side.
- Mirror to Left: replace every different item on Left, delete Left orphans, copy Right orphans to Left.
- Mirror to Right: replace every different item on Right, delete Right orphans, copy Left orphans to Right.
- A preview lists every copy and delete before anything runs; each row can be excluded
  (help: dir_sync_how_to_sync, "Actions > Exclude").
- Confirmations are shown by default (help: optionsop "prompts for confirmation by default").
- File filters are respected during file actions (help: optionsop, dir_filtering_the_view).
- Copies keep the source file's modified time.

## Text compare (help: viewtext, editing_text, sessiontext; strings "Important difference",
"Unimportant difference")

- Two files side by side; lines aligned by a minimum-change diff.
- Important difference: red background (insertions, deletions, changes).
- Unimportant difference: blue background, shown when lines match after the
  ignore options. Red takes precedence over blue (help: viewtext).
- Next / Previous difference moves between difference sections.
- Copy a difference section to the other side, then save the file.
- Edit mode: both panes become editable; the comparison updates while typing (help: editing_text).
- Visible whitespace shows spaces and tabs (help: editing_text).
- Ignore case and ignore whitespace are off by default, estimated.
- Context lines shown with "Show differences only": 3, estimated (help: optionsop/optionstext names the setting, default not stated).

## Hex compare (help: viewhex, sessionhex, formathex)

- Byte-by-byte side-by-side view with offset, hex and text columns.
- Differing bytes are highlighted. Next / Previous difference jumps between differing rows.
- Bytes per row: 16, estimated (not found in the binary strings).

## Which view opens (help: dir_understanding_the_display, viewtext, viewhex)

- Double-clicking a pair of files opens Text Compare when both files are text,
  otherwise Hex Compare. Rule chosen here: text means valid UTF-8 with no zero bytes.
  Not from the binary: estimated.

## Folder scan fix (person's report: right folder empty while folders are present)

- Entries the scan cannot read the normal way are now kept (their link or size is read directly), not dropped.
- Folder links are followed, up to 32 levels deep, so folders behind links are listed.
- If either folder cannot be read, a red notice names the side, the path and the reason, and the
  view says "Nothing to show" when nothing matches. Before, the side was silently empty.
- Pasted paths are cleaned first: spaces at the ends, surrounding quotes, a "file://" prefix and "~" for the home folder (unit test pasted_paths_are_cleaned). Not from the binary: estimated.
- The right folder /mnt/ext2/Music/Music exists and lists on this machine (checked with ls); the earlier message came from a path that could not be read at that time.
- Not reproduced here: the person's real right folder was not available. Covered by the unit test
  right_only_folders_are_listed (folders present only on the right are listed and visible).
