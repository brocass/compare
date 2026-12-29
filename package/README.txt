Compare
=======

A Beyond Compare style comparison tool: folder compare with sync operations,
text and hex compare, and media metadata comparison — built with Rust + egui.

Install (any Linux, no administrator rights needed):

    tar -xzf compare-<version>-linux-x86_64.tar.gz
    cd compare-<version>-linux-x86_64
    ./install.sh

The program is placed in ~/.local/bin/compare and appears in your app menu
as "Compare". Remove it again with ./install.sh --uninstall.

Sessions are saved in ~/.local/share/compare-app/sessions.json.

On Omarchy, the installer also adds Compare's icon templates to the Papercraft
and Arcade icon sets under ~/.config/omarchy/icons so the launcher icon follows
the active theme's colours.
