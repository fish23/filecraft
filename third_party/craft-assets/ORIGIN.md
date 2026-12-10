# ORIGIN — craft-assets

- Upstream: https://github.com/storytold/craft-libs
- Commit: `cf9e16e0f7b067f48f786d9a4ef4077021d15534`
- Branch at harvest: `main`
- License: MIT OR Apache-2.0 (themes); ISC (Lucide); OFL-1.1 (Inter)
- Harvest config: `scripts/harvest/craft-assets.toml`

## Local modifications

- None to the files: copied byte for byte. `Cargo.toml` and `src/lib.rs` are generated (embedding only).

- `themes/`: Craft colour themes, token format of crate craft-theme (schema 1). Each has a `light` and/or `dark` token set; `variants` says which.
- `icons/lucide/`: Lucide 1.63.0 via craft-libs (unchanged files, ISC). Stroke icons on a 24-unit grid.
- `fonts/inter/`: Inter, the Craft suite's UI face (OFL-1.1). Replaces Ubuntu-Light as the proportional face (D-24).

## Files

| File | Upstream path | SHA-256 |
|---|---|---|
| `themes/pro.json` | `crates/theme/themes/pro.json` | `a793f462c990e2a19158d1aa24c11b7075d9b9fb5357ed9e562c50dbb3e286d6` |
| `themes/pro-light-gray.json` | `crates/theme/themes/pro-light-gray.json` | `e61ce119105cc766b2466fccb083575b109e176c4b916a743ccba34ad9a09930` |
| `themes/graphite.json` | `crates/theme/themes/graphite.json` | `d66ee923b601150bba1deb5d369c9e9d506b252f741adc37805a44ebcf4c16b0` |
| `themes/studio.json` | `crates/theme/themes/studio.json` | `15286ba4d33abad6d57f52b755c78e73d19530d6d4e0c35c4afe9514d4cd9f10` |
| `themes/adwaita.json` | `crates/theme/themes/adwaita.json` | `3ad99d6f8b2db22bac912b75468ad94c074fcf0f338f553f2b8a02425142ebf3` |
| `themes/breeze.json` | `crates/theme/themes/breeze.json` | `444a2b35f20015cbf352f70901f0012ab041a23d5f927ef5bad81c9bda7cfc00` |
| `themes/classic.json` | `crates/theme/themes/classic.json` | `05928aff6cca3de0c9f558cef55ccacff87ba32b70ab51baed52f6cdf1bd6209` |
| `themes/soft.json` | `crates/theme/themes/soft.json` | `530fd2d843879248c52c664980f00a6d1abebb9ae2e64e9cae890c15bc1331b5` |
| `themes/tokyo-night.json` | `crates/theme/themes/tokyo-night.json` | `9108e9b32de5cdd96238b8a8430be2dc2945da009e2e12ab6541b90d872d0785` |
| `themes/nord.json` | `crates/theme/themes/nord.json` | `2dd91391bdf8d488ba5349c5521a0afad78dfe7d09dd0996d2eddea58fc67af7` |
| `themes/one-dark.json` | `crates/theme/themes/one-dark.json` | `6b0626f10c7bd51c028213e912154035366ede43c627d2050083fac63efe7ba0` |
| `themes/gruvbox.json` | `crates/theme/themes/gruvbox.json` | `2d468986bf4ebdf15b56dafd510ea5cdd66b4bebb6b994facc423c9870f6b932` |
| `themes/solarized-dark.json` | `crates/theme/themes/solarized-dark.json` | `a772359020c3e8df2acb2141ba7879a1088e06f7431c6e9276f5f08d2fbabd54` |
| `themes/solarized-light.json` | `crates/theme/themes/solarized-light.json` | `faf0b0dc4c171531d6a41c9b22ca30e41d6705563909f344a79066da6df7ccd9` |
| `icons/lucide/LICENSE` | `crates/ui-contract/icons/lucide/LICENSE` | `b495047bd93a9b06913511076f504daba17d5bbeb3e0650f3bb53a4220329c57` |
| `icons/lucide/arrow-left.svg` | `crates/ui-contract/icons/lucide/arrow-left.svg` | `cf97571a9aa59160a6c3020fa91403e25077b187bceaea170a985324e8a94a1e` |
| `icons/lucide/arrow-up.svg` | `crates/ui-contract/icons/lucide/arrow-up.svg` | `085b42e4779941a3e05560fdcf6c4a4749b0477c22ecb72e80d991b3fda1382a` |
| `icons/lucide/arrow-down.svg` | `crates/ui-contract/icons/lucide/arrow-down.svg` | `c025be3198f68495ee6083685120681f420792f82dd3709ec91e93bde10f0a5c` |
| `icons/lucide/chevron-down.svg` | `crates/ui-contract/icons/lucide/chevron-down.svg` | `66ea878e72ed3488bb3b464c39dfdccee8d1f78e560dccea40e5e12da0e87e87` |
| `icons/lucide/chevron-right.svg` | `crates/ui-contract/icons/lucide/chevron-right.svg` | `2758143d7b2434e4aa7307dfd34405c87909ff4052f21b5f3f40d45224b4f19b` |
| `icons/lucide/folder.svg` | `crates/ui-contract/icons/lucide/folder.svg` | `1ecd1defa2080361a0b1615fdf7657133817353f85d31d6ebab9b956c59198a4` |
| `icons/lucide/folder-open.svg` | `crates/ui-contract/icons/lucide/folder-open.svg` | `ee57452b40e71df310214091dd9da1941a397c83197b8ff8d7ae66dd4242578b` |
| `icons/lucide/file.svg` | `crates/ui-contract/icons/lucide/file.svg` | `689a984ee58fe7f1cf8ca2d187c3a35b412a1dd09c1ff8571c1b9b7112b103fc` |
| `icons/lucide/refresh-cw.svg` | `crates/ui-contract/icons/lucide/refresh-cw.svg` | `2e10dd403c85a24f163d59fc6151aa21147fe9402e1305dfc8979208caee8944` |
| `icons/lucide/list.svg` | `crates/ui-contract/icons/lucide/list.svg` | `519df5ca05e54549f750b3c701a2643fef96aa1d10b8b94d576176e859091bff` |
| `icons/lucide/layout-grid.svg` | `crates/ui-contract/icons/lucide/layout-grid.svg` | `f6375ee90a2da2166535796edbb1abd76a4c1bfc3b9ea3e9b3bae12f3bb317f2` |
| `icons/lucide/info.svg` | `crates/ui-contract/icons/lucide/info.svg` | `bc977a64eb96f3e9c1041ffd09a3fceb70e3e65c02b571f76064062ed31f3cb9` |
| `icons/lucide/search.svg` | `crates/ui-contract/icons/lucide/search.svg` | `283d371c2e433817bb9c0c8310caa6c77fa4177c0f4f1168d9c83b97af7389dc` |
| `icons/lucide/bookmark.svg` | `crates/ui-contract/icons/lucide/bookmark.svg` | `1b499e151dd6d0a628732e4b68b67b49462e4de64f96f54e18e753572e5a974e` |
| `icons/lucide/star.svg` | `crates/ui-contract/icons/lucide/star.svg` | `5cd2f3f6deb7873d9ff4b65609ac57d13194e563178c67269738a4c729f75243` |
| `icons/lucide/settings.svg` | `crates/ui-contract/icons/lucide/settings.svg` | `0ae27fd0f81999229e3127ac96c5b32edfea448e291d509e76212b917551d66b` |
| `icons/lucide/x.svg` | `crates/ui-contract/icons/lucide/x.svg` | `4a9cdab38fbb96162e7dace28e33f4ca0e49d8963a6162abc3d4691b7d675117` |
| `icons/lucide/copy.svg` | `crates/ui-contract/icons/lucide/copy.svg` | `ea80e566c7a12628a447cb53179b19aea4f60b9143e2becd0d0f20bf260e5718` |
| `icons/lucide/trash.svg` | `crates/ui-contract/icons/lucide/trash.svg` | `27299f69ad7c6272be64b1b8e2d48cbd6dcf0ef0d4f92827a1affa945c91700e` |
| `icons/lucide/pause.svg` | `crates/ui-contract/icons/lucide/pause.svg` | `c2c54d1582adabe452028fa89f62326558f14fa01b372c64ba7c43b03ba1c1a0` |
| `icons/lucide/play.svg` | `crates/ui-contract/icons/lucide/play.svg` | `1682fc1b9485ea76673e88988a7d08d563d12fcdab662d43dbe1cc5ef2c4b299` |
| `icons/lucide/sun.svg` | `crates/ui-contract/icons/lucide/sun.svg` | `e8d717d6f3aafeb1997950191472e20d8eba6b810f57ce40246c4961ccb29599` |
| `icons/lucide/moon.svg` | `crates/ui-contract/icons/lucide/moon.svg` | `78d469251e26e8a49d6daa149bf4d03fffd42a13fa2c459b9ce955f7fa740e24` |
| `icons/lucide/eye.svg` | `crates/ui-contract/icons/lucide/eye.svg` | `5bf90197dd7629cad64a2e48d1186a71559deb6121207d10e3dc5b19ebaffdcf` |
| `icons/lucide/pencil.svg` | `crates/ui-contract/icons/lucide/pencil.svg` | `7e1ca7a6f5c1eb949671df762f2baadd32f5bd841d43153c3a15279af7d78d0c` |
| `icons/lucide/house.svg` | `crates/ui-contract/icons/lucide/house.svg` | `070b85a60badbe65e80f0b764fa49737d564e72664a3035c779f0a111e2fefad` |
| `fonts/inter/Inter-Regular.ttf` | `crates/ui-contract/fonts/inter/Inter-Regular.ttf` | `68042b1e1e8f25e38a1c305812d3649b278b6824ac64cfeb1e578599eed38f7f` |
| `fonts/inter/Inter-SemiBold.ttf` | `crates/ui-contract/fonts/inter/Inter-SemiBold.ttf` | `eabf648eec1ac288bb64d934ce00cd2900d2c3163668bfe1200c64d3fa8b4faf` |
| `fonts/inter/OFL.txt` | `crates/ui-contract/fonts/inter/OFL.txt` | `262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a` |
