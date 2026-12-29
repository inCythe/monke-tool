package com.monke.tool

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import android.content.ClipData
import android.content.ClipboardManager
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Whole looks to start from. They change colours, background and corners, never sizes or what is shown. */
private enum class Preset(val label: String, val skin: Skin) {
    Monke("Monke", Skin()),
    Night("Night", Skin(AccentColor.Violet, Backdrop.Leaves, Ground.Night)),
    Ocean("Ocean", Skin(AccentColor.Blue, Backdrop.Waves, Ground.Ocean)),
    Jungle("Jungle", Skin(AccentColor.Green, Backdrop.Leaves, Ground.Jungle)),
    Ember("Ember", Skin(AccentColor.Orange, Backdrop.Hills, Ground.Ember)),
    Berry("Berry", Skin(AccentColor.Pink, Backdrop.Bubbles, Ground.Berry, round = 120)),
    Space("Space", Skin(AccentColor.Violet, Backdrop.Stars, Ground.Black, panel = 85)),
    Banana("Banana", Skin(AccentColor.Banana, Backdrop.Squares, Ground.Graphite, round = 50)),
    Black("Black", Skin(AccentColor.Teal, Backdrop.Plain, Ground.Black, round = 60, panel = 100));

    fun on(s: Skin) = s.copy(accent = skin.accent, backdrop = skin.backdrop, ground = skin.ground, round = skin.round, panel = skin.panel)
}

@OptIn(ExperimentalLayoutApi::class)
/** The Look page. [cards]: the switches about cards that the engine keeps by themselves. */
@Composable
internal fun LookSettings(model: AppModel, skin: Skin, pick: (Skin) -> Unit, cards: @Composable () -> Unit) {
    val (armed, confirm) = rememberConfirm()
    val stack = narrow()

    val now = partsSoFar(5, first = 1, step = 1)
    Title("Themes", "A look to start from. Change anything below.")
    ListCard { Tiles(Preset.entries, { it.on(skin) == skin }, { it.label }, { pick(it.on(skin)) }) { p -> Sample(p.skin) } }

    if (now < 2) return
    Title("Colours")
    ListCard {
        SettingRow("Ground", "Panels, buttons and the page behind them", stack) {
            Tiles(Ground.entries, { it == skin.ground }, { it.label }, { pick(skin.copy(ground = it)) }, tight = true) { g -> Ball(g.chrome, g.night) }
        }
        Divider()
        SettingRow("Accent colour", "Buttons, switches and what is chosen", stack) {
            Tiles(AccentColor.entries, { it == skin.accent }, { it.label }, { pick(skin.copy(accent = it)) }, tight = true) { a -> Ball(a.main, a.deep) }
        }
        Divider()
        SettingRow("Your own colour", "Slide to any accent colour", stack) {
            Slide(skin.accent.hue ?: 0, 0..359, "Accent colour", track = RAINBOW) { pick(skin.copy(accent = AccentColor.ofHue(it))) }
        }
        Divider()
        SettingRow("State colours", "In game, starting, needs a look, problem", stack) {
            Tiles(StateColors.entries, { it == skin.states }, { it.label }, { pick(skin.copy(states = it)) }, tight = true) { s ->
                Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
                    listOf(s.ok, s.move, s.warn, s.bad).forEach { Box(Modifier.size(8.dp).background(it, CircleShape)) }
                }
            }
        }
    }

    if (now < 3) return
    Title("Background")
    ListCard {
        Tiles(Backdrop.entries.filter { it != Backdrop.Picture }, { it == skin.backdrop }, { it.label }, { pick(skin.copy(backdrop = it)) }) { b ->
            Box(Modifier.size(74.dp, 42.dp).background(Night, RoundedCornerShape(RADIUS_XS)), contentAlignment = Alignment.Center) { Sample(skin.copy(backdrop = b), small = true) }
        }
        Divider()
        OwnPicture(model, skin, pick)
        if (skin.backdrop == Backdrop.Picture) {
            Divider()
            SlideRow("Darken the picture", "So that words on it stay readable", skin.dim, 0..90, 5, "%") { pick(skin.copy(dim = it)) }
        }
        Divider()
        SlideRow("Solid panels", "Lower lets the background shine through", skin.panel, 60..100, 5, "%") { pick(skin.copy(panel = it)) }
    }

    if (now < 4) return
    Title("Shape and text")
    ListCard {
        SlideRow("Round corners", "0 makes everything square", skin.round, 0..200, 10, "%") { pick(skin.copy(round = it)) }
        Divider()
        ChoiceRow("Button style", "", ButtonLook.entries.map { it to it.label }, skin.look) { pick(skin.copy(look = it)) }
        Divider()
        ChoiceRow("Size of everything", "Smaller shows more at once", listOf(80, 90, 100, 110, 125).map { it to "$it%" }, skin.size) { pick(skin.copy(size = it)) }
        Divider()
        ChoiceRow("Text size", "On top of the size of everything", listOf(85, 100, 115, 130).map { it to "$it%" }, skin.text) { pick(skin.copy(text = it)) }
        Divider()
        ChoiceRow("Font", "Some phones do not have every one", Letters.entries.map { it to it.label }, skin.letters) { pick(skin.copy(letters = it)) }
        Divider()
        SwitchRow("Animations", "Off is a little lighter for the phone", skin.motion) { pick(skin.copy(motion = it)) }
    }

    if (now < 5) return
    Title("Clients page")
    ListCard {
        ChoiceRow("Cards in a row", "Fewer if they would get too narrow", listOf(0 to "Auto", 1 to "1", 2 to "2", 3 to "3", 4 to "4"), skin.columns) { pick(skin.copy(columns = it)) }
        Divider()
        ChoiceRow("Order of cards", "", listOf(false to "By client", true to "Problems first"), skin.troubleFirst) { pick(skin.copy(troubleFirst = it)) }
        Divider()
        ChoiceRow("Buttons on cards", "", CardButtons.entries.map { it to it.label }, skin.buttons) { pick(skin.copy(buttons = it)) }
        Divider()
        ChoiceRow("Buttons show", "Icons alone leave more room for the picture", CardWords.entries.map { it to it.label }, skin.words) { pick(skin.copy(words = it)) }
        Divider()
        SlideRow("Card height", "Cards never get too low for their buttons", skin.tall, 60..160, 10, "%") { pick(skin.copy(tall = it)) }
        Divider()
        SlideRow("Coloured edge", "The light around a card that shows its state", skin.glow, 0..100, 10, "%") { pick(skin.copy(glow = it)) }
        Divider()
        SlideRow("Shade on pictures", "The dark behind words and buttons", skin.shade, 30..100, 10, "%") { pick(skin.copy(shade = it)) }
        Divider()
        SwitchRow("Time in game", "", skin.time) { pick(skin.copy(time = it)) }
        Divider()
        SwitchRow("FPS", "", skin.fps) { pick(skin.copy(fps = it)) }
        Divider()
        SwitchRow("“Executor loaded”", "When it is missing, cards always say so", skin.executor) { pick(skin.copy(executor = it)) }
        Divider()
        cards()
        Divider()
        SwitchRow(
            "Hide account names", "Monke shows “Account A” instead, also in Activity. Discord, saved logs and the game itself still show the names.",
            skin.hideNames,
        ) { pick(skin.copy(hideNames = it)) }
        Divider()
        SwitchRow("App names", "On cards and in the opened client", skin.appNames) { pick(skin.copy(appNames = it)) }
        Divider()
        SwitchRow("RAM, CPU and disk", "The meters at the top", skin.meters) { pick(skin.copy(meters = it)) }
        Divider()
        SwitchRow("Large logo", "In the middle of the top bar on wide screens", skin.bigLogo) { pick(skin.copy(bigLogo = it)) }
        Divider()
        SwitchRow("Client letters", "The tiles that open a client from every page", skin.tiles) { pick(skin.copy(tiles = it)) }
    }
    Spacer(Modifier.height(12.dp))
    val sure = armed == "look"
    val clip = LocalContext.current.getSystemService(ClipboardManager::class.java)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        GhostButton("Copy look", Ico.Copy) {
            val done = runCatching { clip.setPrimaryClip(ClipData.newPlainText("Monke look", skin.toText())) }.isSuccess
            if (done) model.toast("Look copied. Paste it here or in another Monke.") else model.toast("The phone did not let Monke copy", error = true)
        }
        GhostButton("Paste look", Ico.Check) {
            val text = runCatching { clip.primaryClip?.getItemAt(0)?.text?.toString() }.getOrNull().orEmpty()
            val new = Skin.ofText(text, skin)
            if (new != null) pick(new) else model.toast("No look copied. Tap Copy look first, also on another phone.", error = true)
        }
        GhostButton(if (sure) "Reset the look?" else "Reset look", Ico.Rotate, color = if (sure) Err else Fg) {
            // The chosen picture stays on the phone, so it can be chosen again.
            if (confirm("look")) pick(Skin(picture = skin.picture, hideNames = skin.hideNames))
        }
    }
    Spacer(Modifier.height(4.dp))
}

private val RAINBOW = (0..12).map { AccentColor.ofHue(it * 30 % 360).main }

@Composable
private fun Title(title: String, note: String = "") {
    Column(Modifier.padding(top = if (title == "Themes") 0.dp else 14.dp, bottom = 7.dp)) { Section(title, note) }
}

@Composable
private fun SlideRow(label: String, note: String, value: Int, range: IntRange, step: Int, unit: String, onChange: (Int) -> Unit) {
    SettingRow(label, note, narrow()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Slide(value, range, label, step, onChange = onChange)
            Text("$value$unit", Modifier.width(46.dp).padding(start = 8.dp), color = Fg, fontSize = META, fontWeight = FontWeight.SemiBold, maxLines = 1)
        }
    }
}

/** Equal choices with a picture above their name; the chosen one is lit. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun <T> Tiles(all: List<T>, on: (T) -> Boolean, name: (T) -> String, onPick: (T) -> Unit, tight: Boolean = false, picture: @Composable (T) -> Unit) {
    FlowRow(if (tight) Modifier else Modifier.fillMaxWidth().padding(8.dp), if (tight) Arrangement.Start else Arrangement.spacedBy(4.dp)) {
        all.forEach { t ->
            val chosen = on(t)
            Column(
                Modifier.width(if (tight) 50.dp else 88.dp).semantics { selected = chosen }
                    .press(if (chosen) Track else Color.Transparent, RADIUS_XS, role = Role.RadioButton) { onPick(t) }
                    .padding(horizontal = 2.dp, vertical = 6.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                picture(t)
                Spacer(Modifier.height(4.dp))
                FitText(name(t), if (chosen) Fg else Fg2, MICRO)
            }
        }
    }
}

@Composable
private fun Ball(color: Color, ring: Color) {
    Box(Modifier.size(26.dp).background(ring, CircleShape).padding(2.dp).background(color, CircleShape))
}

/** A page in a few strokes: its background, a panel and a button. [small]: only the background. */
@Composable
private fun Sample(s: Skin, small: Boolean = false) {
    Box(Modifier.size(74.dp, 42.dp)) {
        SceneSample(s, RADIUS_XS)
        if (!small) Column(
            Modifier.align(Alignment.CenterStart).padding(start = 9.dp).background(s.ground.chrome, RoundedCornerShape((6 * s.round / 100).dp)).padding(6.dp),
        ) {
            Box(Modifier.size(26.dp, 3.dp).background(Fg2, CircleShape))
            Spacer(Modifier.height(5.dp))
            Box(Modifier.size(18.dp, 8.dp).background(s.accent.main, RoundedCornerShape((4 * s.round / 100).dp)))
        }
    }
}

/** Chooses a picture from the phone as background. */
@Composable
private fun OwnPicture(model: AppModel, skin: Skin, pick: (Skin) -> Unit) {
    val ctx = LocalContext.current
    // The answer comes later, when other things may have changed.
    val now by rememberUpdatedState(skin)
    val choose = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) model.scope.launch {
            val err = withContext(Dispatchers.IO) { runCatching { keepPicture(ctx, uri) }.exceptionOrNull() }
            if (err == null) pick(now.copy(backdrop = Backdrop.Picture, picture = System.currentTimeMillis()))
            else model.toast("Picture not used: ${err.message ?: "it can’t be read"}", error = true)
        }
    }
    SettingRow("My picture", "Any picture on this phone, also from Download", narrow()) {
        Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
            if (skin.picture > 0 && skin.backdrop != Backdrop.Picture) GhostButton("Use again", Ico.Check) { pick(skin.copy(backdrop = Backdrop.Picture)) }
            GhostButton(if (skin.picture > 0) "Choose another" else "Choose picture", Ico.Picture) {
                if (runCatching { choose.launch("image/*") }.isFailure) model.toast("This phone has no app to choose pictures with", error = true)
            }
        }
    }
}
