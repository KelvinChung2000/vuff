# Changelog

## [0.2.0](https://github.com/KelvinChung2000/vuff/compare/v0.1.0...v0.2.0) (2026-12-19)


### ⚠ BREAKING CHANGES

* most files are formatted differently than in 0.1.0.

### Features

* lay out every statement, lint with useful defaults and format in the editor ([#5](https://github.com/KelvinChung2000/vuff/issues/5)) ([2a72330](https://github.com/KelvinChung2000/vuff/commit/2a72330b4adca4e0a503b6235cd43b67c0a78f81))


### Bug Fixes

* **formatter:** pad ANSI port columns after a packed dimension, never inside it ([#8](https://github.com/KelvinChung2000/vuff/issues/8)) ([9a8ae00](https://github.com/KelvinChung2000/vuff/commit/9a8ae00816df13cac05890977de2a8c3e483394d))


### Performance Improvements

* analyse each file in one CST walk and remove duplicate code ([#6](https://github.com/KelvinChung2000/vuff/issues/6)) ([61be51f](https://github.com/KelvinChung2000/vuff/commit/61be51fcf701ab6681d823f0d903e6f80359b81b))

## [0.1.0](https://github.com/KelvinChung2000/vuff/compare/v0.0.1...v0.1.0) (2026-12-17)


### Features

* add curl, PyPI, Nix and Cargo install paths ([#3](https://github.com/KelvinChung2000/vuff/issues/3)) ([e544afb](https://github.com/KelvinChung2000/vuff/commit/e544afb8d6a49aaf7f1ac85700955aa9e6a88efb))
* **cli:** honour `exclude` and locate parse errors in every command ([2e595b1](https://github.com/KelvinChung2000/vuff/commit/2e595b1705032178657317de66c9fc6779b23633))
* **config:** reject unknown `[option]` keys ([95fee7a](https://github.com/KelvinChung2000/vuff/commit/95fee7aed033f07b69b6d4c73ffbffb08ebbfe22))
* enalbe server and lint ([a2fbcfd](https://github.com/KelvinChung2000/vuff/commit/a2fbcfda38c49c92c09dd8b5a7473f680b5fb967))
* **formatter:** align `?` in multi-line ternary chains ([00adb98](https://github.com/KelvinChung2000/vuff/commit/00adb980d72f6314f063a4ecbb44189b7ab9be56))
* **formatter:** chain-aware indent for ifdef/ifndef directives ([17dadc2](https://github.com/KelvinChung2000/vuff/commit/17dadc2ea7892df34e69383370fbfddf16a27cc3))
* **formatter:** format files that call macros they do not define ([ed08eb4](https://github.com/KelvinChung2000/vuff/commit/ed08eb4478546e72b0bc5e5c7763d7e738cd998a))
* **formatter:** indent every declaration body and align instance names ([f9540ca](https://github.com/KelvinChung2000/vuff/commit/f9540ca4b13f1751a48e8030f14fe56ecc436d54))
* **formatter:** post-`=` anchor for multi-line ternary chains ([d1a630b](https://github.com/KelvinChung2000/vuff/commit/d1a630b820bde19c421ee621c5d4775a52b72d9d))
* **formatter:** preserve macro call sites instead of expansion ([b387bf5](https://github.com/KelvinChung2000/vuff/commit/b387bf5fae1d89a4ff4b72d66558be6f90318a3a))
* newline-triggered wrap policy and CLI sink flags ([4b7ecbc](https://github.com/KelvinChung2000/vuff/commit/4b7ecbc5d7bb32762b80a07098bc9bf3431e6bc4))
* pre-commit hook ([212809d](https://github.com/KelvinChung2000/vuff/commit/212809dd93326aaf53e9236af607896e784d05b6))


### Bug Fixes

* **ci:** make the release and pre-commit paths runnable ([4a968c0](https://github.com/KelvinChung2000/vuff/commit/4a968c08221e72fc58f0465bdb96c99ff436d4f3))
* **formatter:** keep exponent signs and path polarity tight ([6b2178b](https://github.com/KelvinChung2000/vuff/commit/6b2178b64185c9655575bb239a8237aedac36d0b))
* **formatter:** keep port padding outside a packed dimension ([79bf120](https://github.com/KelvinChung2000/vuff/commit/79bf120f6056963db5edd4f9245516a5f23d02a2))
* **formatter:** keep reals and path polarity intact, space binary minus ([be32166](https://github.com/KelvinChung2000/vuff/commit/be321669994b4d477008abc8d0c1c01d9fd3b8e7))
* **formatter:** preserve comments around stripped directives ([24ef776](https://github.com/KelvinChung2000/vuff/commit/24ef776c6178186ba0b568549ef1689a78d64c5f))
* **formatter:** preserve every source token and emit lists in one pass ([c20a114](https://github.com/KelvinChung2000/vuff/commit/c20a114fbbb4be0e80d395a0b3bf864e48e41e9f)), refs [#1](https://github.com/KelvinChung2000/vuff/issues/1)
* **formatter:** re-emit all preprocessor conditional directives ([5a70032](https://github.com/KelvinChung2000/vuff/commit/5a70032adb9f239bb89e7c973c877e5ac69e07ce))
* **formatter:** space binary minus like the other binary operators ([cd249de](https://github.com/KelvinChung2000/vuff/commit/cd249de827c0827c76ae2a1995c22acbea237d57))
* **lint:** resolve includes beside the linted file ([783c5ab](https://github.com/KelvinChung2000/vuff/commit/783c5ab1c00e2485718e9d6b31ffbadb24a2dd12))


### Performance Improvements

* **formatter:** cache all CST masks once per file ([b38b4b0](https://github.com/KelvinChung2000/vuff/commit/b38b4b0bd4b0e0d665057e1f6178fc1ff7ea6c0d))
* **formatter:** replace O(N²) token lookups with offset map ([ba8438b](https://github.com/KelvinChung2000/vuff/commit/ba8438b167814e4202df7210ca8fa3946fdc2f27))
