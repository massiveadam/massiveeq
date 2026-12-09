package io.github.massiveadam.massiveeq.ui

import android.content.Context
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.height
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import io.github.massiveadam.massiveeq.R

/**
 * The desktop's instrument display (crates/massiveeq/src/theme.rs): a black
 * display with four signal colours, each with one meaning. Blue is the left
 * ear and frequency, green is gain and what you hear, red is the right ear
 * and Q, white is the response and values. The accent is separate and marks
 * interface state; like the desktop, it follows the system accent.
 */
object Palette {
    val background = Color(0xFF000000)
    val surface = Color(0xFF0B0B0D)
    val raised = Color(0xFF141417)
    val border = Color(0xFF34343A)
    val rule = Color(0xFF2A2A2F)
    val grid = Color(0xFF232327)
    val gridStrong = Color(0xFF34343A)
    val text = Color(0xFFF2F2EE)
    val muted = Color(0xFF8A8A90)
    val faint = Color(0xFF55555B)
    val blue = Color(0xFF6F82FF)
    val green = Color(0xFF35E08F)
    val red = Color(0xFFFF4F5E)
    val error = red

    /** The display's green until the system accent is read. */
    var accent by mutableStateOf(green)
        private set
    val accentText get() = accent
    val onAccent get() = if (accent.luminance() > 0.35f) Color(0xFF0B0B0C) else text

    fun useSystemAccent(context: Context) {
        val system = dynamicDarkColorScheme(context).primary
        // Keep it visible on the black display, as the desktop does.
        accent = if (system.luminance() < 0.18f) green else system
    }
}

/** The one side margin every screen lines up on. */
val Gutter = 16.dp

/**
 * Room under the last row of a scrolling screen. The status bar along the
 * bottom already keeps everything clear of the system navigation bar.
 */
@androidx.compose.runtime.Composable
fun bottomSafePadding(): androidx.compose.ui.unit.Dp = 16.dp

@androidx.compose.runtime.Composable
fun BottomSafeSpace() = androidx.compose.foundation.layout.Spacer(
    androidx.compose.ui.Modifier.height(bottomSafePadding()),
)

@Composable
fun MassiveWordmark(modifier: Modifier = Modifier) {
    val painter = painterResource(R.drawable.wordmark)
    Image(
        painter = painter,
        contentDescription = "MassiveEQ",
        modifier = modifier.aspectRatio(painter.intrinsicSize.width / painter.intrinsicSize.height),
        contentScale = ContentScale.FillBounds,
    )
}

object Type {
    val interfaceTitle = TextStyle(
        fontFamily = FontFamily(Font(R.font.inter_light, weight = FontWeight.Light)),
        fontSize = 22.sp,
        fontWeight = FontWeight.Light,
        color = Palette.text,
    )
    val interfaceLabel = TextStyle(
        fontFamily = FontFamily(Font(R.font.jetbrains_mono_regular)),
        fontSize = 12.sp,
        letterSpacing = 0.08.em,
    )

    // The brand's two faces, as on the site: Inter (light) for names and
    // prose, JetBrains Mono capitals for labels and figures. These used the
    // system font before, which mixed Roboto weights in with the brand fonts.
    private val inter = FontFamily(Font(R.font.inter_light, weight = FontWeight.Light))
    private val mono = FontFamily(Font(R.font.jetbrains_mono_regular))
    val label = TextStyle(fontFamily = mono, fontSize = 10.sp, letterSpacing = 0.08.em, color = Palette.muted)
    val value = TextStyle(fontFamily = inter, fontSize = 15.sp, color = Palette.text, fontFeatureSettings = "tnum")
    val title = TextStyle(fontFamily = inter, fontSize = 18.sp, color = Palette.text)
    val body = TextStyle(fontFamily = inter, fontSize = 14.sp, color = Palette.text)
    /** Small muted sentences: descriptions, details, messages. Labels stay in [label]. */
    val note = TextStyle(fontFamily = inter, fontSize = 12.sp, lineHeight = 17.sp, color = Palette.muted)
}

@Composable
fun MassiveTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Palette.accent,
            onPrimary = Palette.onAccent,
            background = Palette.background,
            onBackground = Palette.text,
            surface = Palette.surface,
            onSurface = Palette.text,
            surfaceVariant = Palette.raised,
            onSurfaceVariant = Palette.muted,
            surfaceContainer = Palette.surface,
            surfaceContainerHigh = Palette.raised,
            surfaceContainerHighest = Palette.raised,
            outline = Palette.border,
            error = Palette.error,
        ),
        content = content,
    )
}
