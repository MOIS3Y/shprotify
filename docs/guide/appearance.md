<script setup>
import ColorSample from '../.vitepress/theme/ColorSample.vue'
</script>

# Web colors

Each browser remembers its own choice of System, Light or Dark. The server
supplies two palettes. You can change one color for everyone while leaving the
other theme untouched.

## Start with the accent

For a blue accent in the dark theme, pair a light fill with a dark foreground.
The logo follows the accent. Primary buttons have their own pair of colors.

<!--@include: @/.vitepress/config-examples.md#accent-->

Quote each `#RRGGBB` value. [Restart](./configuration.md), reload the page and
select Dark. Check links, the active track, buttons and keyboard focus. To undo
the change, remove the override and restart.

## Try Catppuccin

Switch between Latte and Mocha to preview a track. Expand the palette, then
choose TOML, Compose or Shell. Click the field below the swatches to
select the entire block for copying.

<ColorSample />

## Build your own palette

1. Set `background`, `surface` and `border`. Check `text` and `muted_text` against both backgrounds.
2. Compare `control_surface`, `hover_surface` and `active_surface`. Keep `focus` and `sidebar_focus` visible as you tab through controls.
3. Pair `success` and `warning` with their respective surfaces. Check `danger_text` on `danger_surface` and `danger` as text on the page.
4. Check `artwork_action_text` on `artwork_action` over both light and dark cover art. Use the named swatches for decorative color variations.

[Complete example with color names](https://github.com/MOIS3Y/shprotify/blob/main/examples/shprotify.toml) · [Catppuccin palette](https://catppuccin.com/palette/)
