# ORIGIN — egui-winit

- Upstream: https://github.com/storytold/egui
- Commit: `c4550042e06a4bb43b2c453464b21e247e295dff`
- Branch at harvest: `next`
- Source path: `crates/egui-winit`
- License: MIT OR Apache-2.0
- Harvest config: `scripts/harvest/egui.toml`

## Local modifications

- `Cargo.toml` regenerated: workspace inheritance resolved, dev-dependencies/examples/benches/tests dropped, `publish = false`.
- dependency removed: `accesskit_winit`
- dependency removed: `document-features`
- dependency removed: `serde`
- dependency removed: `webbrowser`
- dependency removed: `image`
- dependency removed: `block2`
- dependency removed: `objc2`
- dependency removed: `objc2-app-kit`
- dependency removed: `objc2-foundation`
- dependency removed: `objc2-ui-kit`
- dependency removed: `windows-sys`
- feature removed: `android-game-activity`
- feature removed: `android-native-activity`
- feature removed: `links`
- feature removed: `clipboard-image`
- target section removed: `cfg(target_os = "macos")`
- target section removed: `cfg(target_os = "ios")`
- target section removed: `cfg(target_os = "windows")`
- target section removed: `cfg(target_os = "linux")`
- patch applied: `third_party/patches/egui-winit/0001-clipboard-text-only.patch`
- Clipboard (text) kept for FC-UX-02; clipboard images, links and AccessKit adapter dropped.
- Patch 0001 gates the arboard image paths behind the removed clipboard-image feature, so arboard builds without image-data (no image crate).

## Files (SHA-256 upstream → SHA-256 in FileCraft)

- `src/clipboard.rs` `7ee883fd48c8294c16bda1f24c74d169e06b2b1595b65309ed63a52fbec22c13` → `3881e6e7df2615117f5a3bce096316e7eebfb53077bd93b492627afe5e15be33`  **modified**
- `src/clipboard_bridge.rs` `a32bdbb78ceac639f613a503b4a2012a420f59502814d3c4f65ab534e825e521` → `a32bdbb78ceac639f613a503b4a2012a420f59502814d3c4f65ab534e825e521`
- `src/clipboard_image.rs` `23334e3bafa374f7103a0656b5c651ad8757529f3e4b5bf60c5fd713d9b67d8a` → `23334e3bafa374f7103a0656b5c651ad8757529f3e4b5bf60c5fd713d9b67d8a`
- `src/dropped_file.rs` `8c5b2e67f09233bea2b515d94215d9f699f787d94461576422fd8356420804c9` → `8c5b2e67f09233bea2b515d94215d9f699f787d94461576422fd8356420804c9`
- `src/held_keys.rs` `fb16aecbf5d6d76780cb1ee087602d077e86572e0909c8c455f42e829d1ff7e5` → `fb16aecbf5d6d76780cb1ee087602d077e86572e0909c8c455f42e829d1ff7e5`
- `src/ime_reset.rs` `d210fdc6e24691fbb10717211e4efa813493b0d9f6ae19c3c92c6c0399e5c2ff` → `d210fdc6e24691fbb10717211e4efa813493b0d9f6ae19c3c92c6c0399e5c2ff`
- `src/ime_surrounding.rs` `0f72028968a36c4c2652e16b8d341f7797a8433fbb962c02e44f863bb6ffe825` → `0f72028968a36c4c2652e16b8d341f7797a8433fbb962c02e44f863bb6ffe825`
- `src/lib.rs` `3316e4fca3b2bceb4345e7f4e50ce0555cdd53a1d7c7ae746fa239455d9d8420` → `3316e4fca3b2bceb4345e7f4e50ce0555cdd53a1d7c7ae746fa239455d9d8420`
- `src/macos_scroll_momentum.rs` `a1f4b8d9b589f9d051add15bb87a619832bb42d3b811cb2e6a5faf3b57c91c28` → `a1f4b8d9b589f9d051add15bb87a619832bb42d3b811cb2e6a5faf3b57c91c28`
- `src/output_selector.rs` `92af3698d4ef14dd9d8e0c7a354bcda8134817d8a9bae1215c35ef04e7d95f1b` → `92af3698d4ef14dd9d8e0c7a354bcda8134817d8a9bae1215c35ef04e7d95f1b`
- `src/safe_area.rs` `7d6efc7d283814d6dcb5e0938225bea19a479a452aa85377092b33e8bd11bb8b` → `7d6efc7d283814d6dcb5e0938225bea19a479a452aa85377092b33e8bd11bb8b`
- `src/window_settings.rs` `08ee88b3a25425fc31c6ec57f60f1747408968174fda6ea86af905618b621751` → `08ee88b3a25425fc31c6ec57f60f1747408968174fda6ea86af905618b621751`
