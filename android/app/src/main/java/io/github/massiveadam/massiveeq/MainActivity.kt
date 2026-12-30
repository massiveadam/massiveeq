package io.github.massiveadam.massiveeq

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Scaffold
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.rememberCoroutineScope
import io.github.massiveadam.massiveeq.ui.MenuButton
import kotlinx.coroutines.launch
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.RowScope
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.lifecycle.viewmodel.compose.viewModel
import io.github.massiveadam.massiveeq.ui.ApkUpdatePrompt
import io.github.massiveadam.massiveeq.ui.EditorModel
import io.github.massiveadam.massiveeq.ui.Gutter
import io.github.massiveadam.massiveeq.ui.SetupItem
import io.github.massiveadam.massiveeq.ui.rememberSetup
import io.github.massiveadam.massiveeq.ui.GlyphIcon
import io.github.massiveadam.massiveeq.ui.Glyph
import io.github.massiveadam.massiveeq.ui.EditorScreen
import io.github.massiveadam.massiveeq.ui.LibraryScreen
import io.github.massiveadam.massiveeq.ui.MassiveTheme
import io.github.massiveadam.massiveeq.ui.MassiveWordmark
import io.github.massiveadam.massiveeq.ui.OutputsScreen
import io.github.massiveadam.massiveeq.ui.Palette
import io.github.massiveadam.massiveeq.ui.Pill
import io.github.massiveadam.massiveeq.ui.Type

class MainActivity : ComponentActivity() {
    private val controller get() = (application as App).controller

    private val captureConsent = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        val consent = result.data
        if (result.resultCode == Activity.RESULT_OK && consent != null) {
            controller.startPlaybackCapture(consent)
        } else {
            controller.capturePermissionDenied("Playback capture was cancelled.")
        }
    }

    private val capturePermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) requestPlaybackCapture()
        else controller.capturePermissionDenied("Android requires audio permission for playback capture.")
    }

    private fun requestPlaybackCapture() {
        if (controller.state.value.mode != PlaybackMode.PlaybackCapture || controller.state.value.enabled) return
        when {
            !ProjectionEngine.canReadRoutes(this) ->
                controller.capturePermissionDenied("Complete the one-time ADB setup in Settings.")
            checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED ->
                capturePermission.launch(Manifest.permission.RECORD_AUDIO)
            else -> {
                val manager = getSystemService(MediaProjectionManager::class.java)
                val request = if (Build.VERSION.SDK_INT >= 34) {
                    manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
                } else {
                    manager.createScreenCaptureIntent()
                }
                captureConsent.launch(request)
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        io.github.massiveadam.massiveeq.ui.Palette.useSystemAccent(this)
        handleDebugCommand(intent)
        setContent { MassiveTheme { Main(controller, ::requestPlaybackCapture) } }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleDebugCommand(intent)
    }

    override fun onResume() {
        super.onResume()
        controller.refreshStatus()
    }

    /** Debug builds take `--es cmd on|off|filters_on|filters_off` so measurement scripts can drive them over adb. */
    private fun handleDebugCommand(intent: Intent?) {
        if (!BuildConfig.DEBUG) return
        when (intent?.getStringExtra("cmd")) {
            "on" -> if (controller.state.value.mode == PlaybackMode.Shizuku) controller.enable()
                else requestPlaybackCapture()
            "off" -> controller.disable()
            "filters_off" -> if (!controller.state.value.filtersOff) controller.toggleFiltersOff()
            "filters_on" -> if (controller.state.value.filtersOff) controller.toggleFiltersOff()
        }
        intent?.removeExtra("cmd")
    }
}

private enum class Tab(val title: String, val glyph: Glyph) {
    Eq("Equalizer", Glyph.Eq), Library("Library", Glyph.Library), Outputs("Outputs", Glyph.Outputs), Settings("Settings", Glyph.Settings),
}

@Composable
private fun Main(controller: Controller, requestPlaybackCapture: () -> Unit) {
    val editor: EditorModel = viewModel { EditorModel(controller) }
    val context = LocalContext.current.applicationContext
    val updates: ApkUpdates = viewModel { ApkUpdates(context) }
    val library by controller.libraryState.collectAsState()
    val engine by controller.state.collectAsState()
    val settings by controller.settings.collectAsState()
    var tab by rememberSaveable { mutableIntStateOf(0) }
    // Sections visited, so system back retraces them before leaving the app.
    var history by rememberSaveable { mutableStateOf(listOf<Int>()) }
    val navigate: (Int) -> Unit = { next ->
        if (next != tab) {
            history = (history - next) + tab
            tab = next
        }
    }

    // Open the profile the current output plays, or the first one.
    LaunchedEffect(library, engine.output) {
        val open = editor.state.value.profileId
        val current = library.profiles.firstOrNull { it.id == open }
        if (current != null) {
            editor.libraryUpdated(current)
            return@LaunchedEffect
        }
        val assigned = engine.output?.let { library.assignments[it.key] }
        val profile = library.profiles.firstOrNull { it.id == assigned } ?: library.profiles.firstOrNull()
        profile?.let(editor::open)
    }

    val setup = rememberSetup(engine) { controller.requestShizukuPermission() }
    // Coming back to the app is when other devices' edits matter: catch up.
    androidx.lifecycle.compose.LifecycleResumeEffect(Unit) {
        controller.appOpened()
        updates.appOpened()
        onPauseOrDispose { }
    }
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    val openMenu: () -> Unit = { scope.launch { drawer.open() } }
    androidx.activity.compose.BackHandler(enabled = !drawer.isOpen && history.isNotEmpty()) {
        tab = history.last()
        history = history.dropLast(1)
    }
    // Declared last so it wins: back closes an open drawer first.
    androidx.activity.compose.BackHandler(enabled = drawer.isOpen) { scope.launch { drawer.close() } }

    ModalNavigationDrawer(
        drawerState = drawer,
        // Swiping only closes it: an edge swipe to open would fight band drags
        // on the graph and the system back gesture.
        gesturesEnabled = drawer.isOpen,
        scrimColor = Color.Black.copy(alpha = 0.6f),
        drawerContent = {
            Drawer(tab, engine, setupProblems = setup.count { !it.ok }) { selected ->
                navigate(selected)
                scope.launch { drawer.close() }
            }
        },
    ) {
        Scaffold(
            containerColor = Palette.background,
            bottomBar = { StatusBar(controller, engine, setup, requestPlaybackCapture) { navigate(Tab.Settings.ordinal) } },
        ) { padding ->
            val modifier = Modifier.padding(padding).fillMaxSize()
            when (Tab.entries[tab]) {
                Tab.Eq -> {
                    val editing by editor.state.collectAsState()
                    val output = engine.output
                    EditorScreen(
                        editor,
                        modifier,
                        outputLabel = output?.label,
                        playingHere = output == null || library.assignments[output.key] == editing.profileId,
                        onUseHere = { output?.let { o -> editing.profileId?.let { controller.assign(o.key, it) } } },
                        onMenu = openMenu,
                        textEditing = settings.textEditor,
                        toneBlocked = when {
                            engine.mode != PlaybackMode.Shizuku -> "THE TONE NEEDS THE SHIZUKU ENGINE"
                            !engine.running -> "TURN ON MASSIVEEQ TO PLAY THE TONE"
                            output != null && library.assignments[output.key] != editing.profileId ->
                                "USE THIS PROFILE HERE TO HEAR THE TONE THROUGH IT"
                            else -> null
                        },
                    )
                }
                else -> Column(modifier) {
                    SectionHeader(Tab.entries[tab].title, openMenu) {
                        if (Tab.entries[tab] == Tab.Outputs) {
                            // One switch for every output; on means filters play.
                            Text("ALL FILTERS", style = Type.label, maxLines = 1)
                            Spacer(Modifier.width(8.dp))
                            Switch(
                                checked = !library.globalBypass,
                                onCheckedChange = { on -> controller.setGlobalBypass(!on) },
                                colors = SwitchDefaults.colors(checkedTrackColor = Palette.accent, checkedThumbColor = Palette.onAccent),
                                modifier = Modifier.semantics { contentDescription = "All filters" },
                            )
                        }
                    }
                    val rest = Modifier.weight(1f).fillMaxWidth()
                    when (Tab.entries[tab]) {
                        Tab.Library -> LibraryScreen(controller, onOpen = { editor.open(it); navigate(0) }, modifier = rest)
                        Tab.Outputs -> OutputsScreen(controller, rest)
                        else -> io.github.massiveadam.massiveeq.ui.SettingsScreen(controller, updates, editor, rest)
                    }
                }
            }
        }
    }
    updates.prompt?.let { release ->
        ApkUpdatePrompt(release) { updates.dismiss(release) }
    }
}

@Composable
private fun SectionHeader(title: String, onMenu: () -> Unit, actions: @Composable RowScope.() -> Unit = {}) {
    Row(
        Modifier.fillMaxWidth().padding(start = Gutter, end = Gutter, top = 8.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MenuButton(onClick = onMenu)
        Spacer(Modifier.width(10.dp))
        Text(title, style = Type.interfaceTitle.copy(fontSize = 16.sp), maxLines = 1, modifier = Modifier.weight(1f))
        actions()
    }
}

/** The app's sections, sliding in from the left. */
@Composable
private fun Drawer(selected: Int, engine: EngineState, setupProblems: Int, onSelect: (Int) -> Unit) {
    ModalDrawerSheet(
        drawerContainerColor = Palette.background,
        drawerShape = RectangleShape,
        windowInsets = WindowInsets.safeDrawing.only(WindowInsetsSides.Vertical + WindowInsetsSides.Start),
        modifier = Modifier.width(280.dp),
    ) {
        Column(Modifier.fillMaxSize().padding(horizontal = Gutter)) {
            Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(vertical = Gutter)) {
                Text(
                    engine.profileName ?: "Nothing playing",
                    style = Type.interfaceTitle,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(bottom = 24.dp),
                )
                Column(Modifier.selectableGroup()) {
                    Tab.entries.forEachIndexed { index, tab ->
                        val active = index == selected
                        val ink = if (active) Palette.text else Palette.muted
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = 52.dp)
                                .clip(androidx.compose.foundation.shape.RoundedCornerShape(50))
                                .background(if (active) Palette.raised else Color.Transparent)
                                .border(1.dp, if (active) Palette.border else Color.Transparent, androidx.compose.foundation.shape.RoundedCornerShape(50))
                                .selectable(selected = active, role = Role.Tab) { onSelect(index) }
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            GlyphIcon(tab.glyph, ink)
                            Spacer(Modifier.width(16.dp))
                            Text(
                                tab.title.uppercase(),
                                style = Type.interfaceLabel.copy(color = ink),
                                modifier = Modifier.weight(1f),
                            )
                            if (tab == Tab.Settings && setupProblems > 0) {
                                Spacer(Modifier.width(8.dp))
                                Text("$setupProblems", style = Type.interfaceLabel.copy(color = Palette.red))
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.fillMaxWidth().height(1.dp).background(Palette.rule))
            Spacer(Modifier.height(Gutter))
            MassiveWordmark(Modifier.fillMaxWidth())
            Spacer(Modifier.height(20.dp))
        }
    }
}

/**
 * What is playing right now, along the bottom: the output, the profile it
 * plays (or why nothing is), the filters toggle and the master switch.
 */
@Composable
private fun StatusBar(
    controller: Controller,
    engine: EngineState,
    setup: List<SetupItem>,
    requestPlaybackCapture: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val context = LocalContext.current
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { }
    Column(Modifier.fillMaxWidth().background(Palette.surface).navigationBarsPadding()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Palette.grid))
        Column(Modifier.padding(horizontal = Gutter, vertical = 8.dp)) {
            // With large system fonts the pill and switch leave the names no
            // room, so they move to a line of their own.
            val status: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {
                Box(
                    Modifier.size(8.dp).clip(androidx.compose.foundation.shape.CircleShape)
                        .background(if (processing(engine)) Palette.green else Palette.faint),
                )
                Spacer(Modifier.width(10.dp))
                Column(Modifier.weight(1f), verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(4.dp)) {
                    Text((engine.output?.label ?: "No output").uppercase(), style = Type.label, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        playingLine(engine),
                        style = Type.value.copy(color = if (processing(engine)) Palette.text else Palette.muted),
                        maxLines = if (processing(engine)) 1 else 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            val controls: @Composable () -> Unit = {
                if (engine.enabled && engine.running && engine.profileName != null) {
                    Pill(
                        if (engine.filtersOff) "FILTERS OFF" else "FILTERS ON",
                        active = !engine.filtersOff,
                        activeColor = Palette.green,
                    ) {
                        controller.toggleFiltersOff()
                    }
                    Spacer(Modifier.width(8.dp))
                }
                Switch(
                    checked = engine.enabled,
                    onCheckedChange = { on ->
                        if (on && engine.mode == PlaybackMode.PlaybackCapture) {
                            requestPlaybackCapture()
                        } else if (on) {
                            if (context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
                                notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
                            }
                            controller.enable()
                        } else {
                            controller.disable()
                        }
                    },
                    colors = SwitchDefaults.colors(checkedTrackColor = Palette.accent, checkedThumbColor = Palette.onAccent),
                )
            }
            if (io.github.massiveadam.massiveeq.ui.crowded()) {
                Row(verticalAlignment = Alignment.CenterVertically) { status() }
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = androidx.compose.foundation.layout.Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) { controls() }
            } else {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    status()
                    controls()
                }
            }
            // The first thing the EQ needs but doesn't have, with its fix; the
            // rest wait in Settings, which the count opens.
            val problems = setup.filter { !it.ok }
            problems.firstOrNull()?.let { item ->
                Warning(item, more = problems.size - 1, onMore = onOpenSettings)
            }
            engine.error?.let {
                // Lined up with the text above, past the status dot.
                Text(
                    it,
                    style = Type.note.copy(color = Palette.error),
                    maxLines = 3,
                    modifier = Modifier.padding(start = 18.dp, top = 8.dp),
                )
            }
        }
    }
}

private fun processing(engine: EngineState) =
    engine.enabled && engine.running && (engine.mode == PlaybackMode.Shizuku || engine.captureActive) &&
        !engine.globalBypass && engine.profileName != null && !engine.filtersOff

private fun playingLine(engine: EngineState): String = when {
    !engine.enabled -> "EQ off: playing unprocessed"
    engine.mode == PlaybackMode.Shizuku && engine.shizuku != ShizukuState.Ready -> "Waiting for Shizuku"
    engine.stopped -> "Stopped: playing unprocessed"
    !engine.running -> "Starting…"
    engine.mode == PlaybackMode.PlaybackCapture && !engine.captureActive ->
        engine.captureStatus ?: "Waiting for capturable audio"
    engine.globalBypass -> "All filters off"
    engine.profileName == null -> "On · no profile for this output"
    engine.filtersOff -> "${engine.profileName} (filters off)"
    else -> engine.profileName
}

@Composable
private fun Warning(item: SetupItem, more: Int, onMore: () -> Unit) {
    val context = LocalContext.current
    Row(Modifier.padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(8.dp).clip(androidx.compose.foundation.shape.CircleShape).background(Palette.red))
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f), verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(4.dp)) {
            Text(item.title.uppercase(), style = Type.label.copy(color = Palette.red))
            Text(item.detail, style = Type.note.copy(color = Palette.text), maxLines = 3)
            if (more > 0) {
                Text(
                    "+$more MORE IN SETTINGS",
                    style = Type.label.copy(color = Palette.accentText),
                    modifier = Modifier.clickable(onClick = onMore),
                )
            }
        }
        item.action?.let {
            Spacer(Modifier.width(8.dp))
            Pill(it, active = true) { item.fix(context) }
        }
    }
}

