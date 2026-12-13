// three.js's and PlayCanvas's sides of the `ui.*` cases: none, on purpose.
//
// - ui.frame (the game's HUD, joined from games/shinobi-society/tools/bench): three.js has no UI
//   layout. PlayCanvas's ElementComponent + LayoutGroupComponent is not flexbox (no absolute insets
//   in percent, no flex-grow against fixed siblings, no gap with cross-axis alignment as the HUD
//   document uses), and its text elements need an MSDF or canvas font asset: the HUD's TrueType
//   font cannot be measured headless (a canvas font needs a DOM canvas), so it could not lay out
//   the same tree.
// - ui.text: three.js's FontLoader + TextGeometry triangulates outlines (meshes, not rasterised
//   glyphs); PlayCanvas's TextElement only lays out quads over a prebuilt MSDF atlas and never
//   rasterises a glyph. Neither does the same work.

export default {};
