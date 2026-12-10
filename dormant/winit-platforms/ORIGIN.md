# ORIGIN — winit-platforms

- Upstream: https://github.com/storytold/winit
- Commit: `3fd7ae64762f82a73b78bd24f453f82c4291067d`
- Branch at harvest: `craft/0.30.13`
- Source path: `.`
- License: Apache-2.0
- Harvest config: `scripts/harvest/winit.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- Re-activation: copy the sources back into third_party/winit/src and merge Cargo.fragment.toml into its manifest (same process as an update, SPEC §1.4.6).
- Not a Cargo package; outside the workspace (SPEC D-03).

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `src/platform/macos.rs` `b5eefe259ed52a09dc4b50b7925dfc85b8ea20a2d37e0e9af86a382248682965` → `b5eefe259ed52a09dc4b50b7925dfc85b8ea20a2d37e0e9af86a382248682965`
- `src/platform/windows.rs` `11bcabf69461f17596d857ad748fdd7e60927f512bad6909326cd4339be01af3` → `11bcabf69461f17596d857ad748fdd7e60927f512bad6909326cd4339be01af3`
- `src/platform_impl/macos/app.rs` `14ba9f49d955a906a115c34fd12fdbbda13ac9b75740606e9fe0daeffa903c5b` → `14ba9f49d955a906a115c34fd12fdbbda13ac9b75740606e9fe0daeffa903c5b`
- `src/platform_impl/macos/app_state.rs` `689b257d8e47b01fece99d09a1792ec0fd5cc596592e0f9957b6255d0e0edce0` → `689b257d8e47b01fece99d09a1792ec0fd5cc596592e0f9957b6255d0e0edce0`
- `src/platform_impl/macos/command_key.rs` `7487fa6e39107a6910134162b3956f992ccea33417e28e798902db537f3527f3` → `7487fa6e39107a6910134162b3956f992ccea33417e28e798902db537f3527f3`
- `src/platform_impl/macos/cursor.rs` `537ee43a90cba74cc73801a45b67ef2356d99c7af12489865d0ff78273c6a9c9` → `537ee43a90cba74cc73801a45b67ef2356d99c7af12489865d0ff78273c6a9c9`
- `src/platform_impl/macos/event.rs` `32d31fdb3bfb38ce6b173aa8aa7be7ab1a71829e6fd8adbd5fd0f66514d45b6c` → `32d31fdb3bfb38ce6b173aa8aa7be7ab1a71829e6fd8adbd5fd0f66514d45b6c`
- `src/platform_impl/macos/event_handler.rs` `05b01ef0413ef0eb1004decf7def1131aa0ac6ce445bbcc03606c9c8b3a862c5` → `05b01ef0413ef0eb1004decf7def1131aa0ac6ce445bbcc03606c9c8b3a862c5`
- `src/platform_impl/macos/event_loop.rs` `3ece9963336da6ba99ddfbaf77b61c96d349b0fc178a6c205272a7bc8182e987` → `3ece9963336da6ba99ddfbaf77b61c96d349b0fc178a6c205272a7bc8182e987`
- `src/platform_impl/macos/ffi.rs` `ae4aed628db11c332c8de422bb181bec15b22e44712b50d0a8eabb98d25f417d` → `ae4aed628db11c332c8de422bb181bec15b22e44712b50d0a8eabb98d25f417d`
- `src/platform_impl/macos/ime_document.rs` `5d65dffb2a017fc2be95cd5aee714d5acc931184b1236e8c08dd53a97989bd30` → `5d65dffb2a017fc2be95cd5aee714d5acc931184b1236e8c08dd53a97989bd30`
- `src/platform_impl/macos/ime_startup.rs` `3b0c8bfabdd1ddfa9f30e5b130e7e8db1cc576c92c1ae8daf5fa0e7a6d8d5b10` → `3b0c8bfabdd1ddfa9f30e5b130e7e8db1cc576c92c1ae8daf5fa0e7a6d8d5b10`
- `src/platform_impl/macos/menu.rs` `b0bcc89693df6c2f5ff5cbfadaad83cff7fd5815483e2aaeea07b55e61a32ceb` → `b0bcc89693df6c2f5ff5cbfadaad83cff7fd5815483e2aaeea07b55e61a32ceb`
- `src/platform_impl/macos/mod.rs` `2b05195d61dc26efd51a9d7a5ab80e3b92b59349a08e96c5e21658b4fe46ec9d` → `2b05195d61dc26efd51a9d7a5ab80e3b92b59349a08e96c5e21658b4fe46ec9d`
- `src/platform_impl/macos/monitor.rs` `456ae20157b0c40f98cf2d7b6850fc07aacb510f5cfda27891c0ffcc2ee47e68` → `456ae20157b0c40f98cf2d7b6850fc07aacb510f5cfda27891c0ffcc2ee47e68`
- `src/platform_impl/macos/observer.rs` `8bad29c3d58b8b832ceadb3a90dd07e997f7db6e63afb1a95da6c524644a0e93` → `8bad29c3d58b8b832ceadb3a90dd07e997f7db6e63afb1a95da6c524644a0e93`
- `src/platform_impl/macos/util.rs` `9c938d322c89cee11fb041ebd43ef77355fb1a38fc77151ce730133929e32955` → `9c938d322c89cee11fb041ebd43ef77355fb1a38fc77151ce730133929e32955`
- `src/platform_impl/macos/view.rs` `3acb616e533b0a0c6b68eafa42a389303baa44e93b35201cdf319c824054e870` → `3acb616e533b0a0c6b68eafa42a389303baa44e93b35201cdf319c824054e870`
- `src/platform_impl/macos/window.rs` `981b8acb0e46f9b153c143b939c8e39a63b994b5d3f8f0c0f24c56b2993bd1f8` → `981b8acb0e46f9b153c143b939c8e39a63b994b5d3f8f0c0f24c56b2993bd1f8`
- `src/platform_impl/macos/window_delegate.rs` `abab317f291ff27e3eebe6dad16d1d490bc035c65feeb2328bca235d2c6d1af3` → `abab317f291ff27e3eebe6dad16d1d490bc035c65feeb2328bca235d2c6d1af3`
- `src/platform_impl/windows/dark_mode.rs` `256792d9003bd93b32529c4e73cdea0ff451e62cfa4bb96c98dd617f545b4d72` → `256792d9003bd93b32529c4e73cdea0ff451e62cfa4bb96c98dd617f545b4d72`
- `src/platform_impl/windows/definitions.rs` `d3eb11a33c6daf98682796f7c019238fdc8bd2d389119699a20c1ed7d9dbddaf` → `d3eb11a33c6daf98682796f7c019238fdc8bd2d389119699a20c1ed7d9dbddaf`
- `src/platform_impl/windows/dpi.rs` `de57490ede1509fadd0b92404450bb1044aa42fb59a14619e32497618e1dac46` → `de57490ede1509fadd0b92404450bb1044aa42fb59a14619e32497618e1dac46`
- `src/platform_impl/windows/drop_handler.rs` `47abcad8770ba1d5ec8c877c8e725aa330c472ef07ec4ffcb60c1e7ae33c41c8` → `47abcad8770ba1d5ec8c877c8e725aa330c472ef07ec4ffcb60c1e7ae33c41c8`
- `src/platform_impl/windows/event_loop.rs` `74221e7c19fc48ad4dc8d17640cabda4812051a04f83fb07b3919be68a4e9dd0` → `74221e7c19fc48ad4dc8d17640cabda4812051a04f83fb07b3919be68a4e9dd0`
- `src/platform_impl/windows/icon.rs` `89dd2f1e567852327cdc20adfb78ce12404f9ecc6786178d4caffe425a8d96c5` → `89dd2f1e567852327cdc20adfb78ce12404f9ecc6786178d4caffe425a8d96c5`
- `src/platform_impl/windows/ime.rs` `56dacdc82ac16cd0e7a9a44e9fcb89b46c5fe05e09ca97f13efb2f2ab5f6a6b0` → `56dacdc82ac16cd0e7a9a44e9fcb89b46c5fe05e09ca97f13efb2f2ab5f6a6b0`
- `src/platform_impl/windows/ime_caret.rs` `7151c7cb81eb22f519b8f0737c712bdff2b31f26eeca6125a318777606c84c4a` → `7151c7cb81eb22f519b8f0737c712bdff2b31f26eeca6125a318777606c84c4a`
- `src/platform_impl/windows/keyboard.rs` `dc2ba5816ed861e3f9b49f03f889ea2166b37bd7566d9b2e98fee9357f3a5809` → `dc2ba5816ed861e3f9b49f03f889ea2166b37bd7566d9b2e98fee9357f3a5809`
- `src/platform_impl/windows/keyboard_layout.rs` `d324796eaf474c35905f1b539cafaedaa3ee639e8ad7ad9ec559aeb2c56cf722` → `d324796eaf474c35905f1b539cafaedaa3ee639e8ad7ad9ec559aeb2c56cf722`
- `src/platform_impl/windows/minimal_ime.rs` `f400011bf7f57b50dd6f47066b6b1f354339217887938c26cbd22a062594805c` → `f400011bf7f57b50dd6f47066b6b1f354339217887938c26cbd22a062594805c`
- `src/platform_impl/windows/mod.rs` `b5e28592abe06e5522f970c6cdb9bbed590d14cb004799d288be1a780b485c17` → `b5e28592abe06e5522f970c6cdb9bbed590d14cb004799d288be1a780b485c17`
- `src/platform_impl/windows/monitor.rs` `fb177904e37746a41ff7607b60863282c505a885180dc9e069904f379b66f206` → `fb177904e37746a41ff7607b60863282c505a885180dc9e069904f379b66f206`
- `src/platform_impl/windows/raw_input.rs` `d36ff2c05cecc97b8b4e293a0a7dff4046a033b128101b07cc04812cbcc24b7a` → `d36ff2c05cecc97b8b4e293a0a7dff4046a033b128101b07cc04812cbcc24b7a`
- `src/platform_impl/windows/util.rs` `beed128bdedfb31daaa28da786bc6bdae037cbb41e5bf4db4d10678a44c72a68` → `beed128bdedfb31daaa28da786bc6bdae037cbb41e5bf4db4d10678a44c72a68`
- `src/platform_impl/windows/window.rs` `c0d3ae1d3b83a5e72f1e1bec443532ac5459e8392cf9721f3c655a1046b93c8e` → `c0d3ae1d3b83a5e72f1e1bec443532ac5459e8392cf9721f3c655a1046b93c8e`
- `src/platform_impl/windows/window_state.rs` `29d395fa2b76006ea9b2e2a0e047ce992e2af68936a0d22bb739162f9cebe9c4` → `29d395fa2b76006ea9b2e2a0e047ce992e2af68936a0d22bb739162f9cebe9c4`
- `src/platform_impl/windows/event_loop/runner.rs` `86680da40cb3bd0173994f2ef7d02f8ee3567e92667f489ae77fa6012374de7a` → `86680da40cb3bd0173994f2ef7d02f8ee3567e92667f489ae77fa6012374de7a`
