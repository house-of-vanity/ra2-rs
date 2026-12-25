# Built-in plugins

Open **Options > Plugins**, select a row and press **OK**. Changes take effect without a restart. **Cancel** discards your edits. A new installation starts with every plugin off.

**Quick Import** (`quick-import`) lets you press Import Bot in Team HQ without selecting a robot slot. It picks the first empty slot. If the team is full, select the robot to replace. With the plugin off, select a slot before importing, as in the original game.

For one run, use `--plugins quick-import`. You can repeat the flag or separate IDs with commas. These choices stay on until exit and do not change saved choices. The game keeps unrecognized IDs in preferences but ignores them. Older versions may reject settings that include the `plugins` field. Turn off all saved plugins before going back.

## Add a plugin

Plugins are Rust modules compiled into the game, not libraries loaded from disk. Start with `src/plugins/quick_import.rs`.

1. Add a module under `src/plugins/` and a `REGISTRY` entry in `src/plugins/mod.rs`. Give it a stable ID for saved preferences, a name and a short description. The Options list comes from this registry.
2. Register systems in `add`. Use `while_on(ID, systems)` so each system checks the current switch before running. Reset any temporary state when the player turns the plugin off.
3. Keep the dependency one way. Plugins may use the game. Outside `src/plugins/`, only `src/lib.rs` installs the layer. Core gameplay must work without it and must not check plugin IDs.
4. Test both positions of the switch and switching during play. Run `cargo test --workspace --locked`. Set `RA2_GAME_DIR` to an installation to include the Options layout tests.
