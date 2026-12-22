package com.monke.tool

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

private fun loadColor(pct: Float): Color = when {
    pct >= 90f -> Err
    pct >= 75f -> Warn
    else -> Accent
}

@Composable
internal fun DashboardPage(model: AppModel, openAccounts: () -> Unit) {
    val ctx = LocalContext.current
    val st = model.stat
    val running = model.running
    val compact = LocalWidthClass.current == WidthClass.Compact

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        PageHeader(
            "Dashboard",
            if (running) "Monitoring for ${fmtSession(st.uptimeSecs)}" else "Monitoring is off",
        ) {
            PrimaryButton(
                text = when (model.transition) {
                    true -> "Starting…"
                    false -> "Stopping…"
                    null -> if (running) "Stop monitoring" else "Start monitoring"
                },
                icon = if (running) Ico.Square else Ico.Play,
                danger = running,
                busy = model.transition != null,
                modifier = if (compact) Modifier.fillMaxWidth() else Modifier,
            ) { model.toggleMonitoring() }
        }
        Spacer(Modifier.height(16.dp))

        Column {
            AnimatedVisibility(model.lastError.isNotEmpty() && !running) {
                Column {
                    Banner(Err, "Monitoring did not start", model.lastError)
                    Spacer(Modifier.height(10.dp))
                }
            }
            AnimatedVisibility(!model.rootOk) {
                Column {
                    Banner(
                        Err,
                        "Root access required",
                        "Monke needs root to launch clients, read logs and switch apps. Grant root to Monke Tool in your root manager or the VSPhone root setting.\n${model.rootMsg}",
                        "Retry root",
                    ) { model.retryRoot() }
                    Spacer(Modifier.height(10.dp))
                }
            }
            AnimatedVisibility(!model.overlayOk) {
                Column {
                    Banner(Warn, "Overlay permission needed", "Used for the landscape lock and floating client windows.", "Grant access") {
                        val i = android.content.Intent(
                            android.provider.Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                            android.net.Uri.parse("package:${ctx.packageName}"),
                        ).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
                        runCatching { ctx.startActivity(i) }
                    }
                    Spacer(Modifier.height(10.dp))
                }
            }
            AnimatedVisibility(!model.usageOk) {
                Column {
                    Banner(Warn, "Usage access needed", "Lets Monke see which app is on screen (focus guard).", "Grant access") {
                        val i = android.content.Intent(android.provider.Settings.ACTION_USAGE_ACCESS_SETTINGS)
                            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
                        runCatching { ctx.startActivity(i) }
                    }
                    Spacer(Modifier.height(10.dp))
                }
            }
        }

        val ramPct = model.live.ramPct10 / 10f
        val cpuPct = model.live.cpuPct.toFloat()
        AutoGrid(
            minItem = 150.dp,
            maxColumns = 4,
            items = listOf(
                { m ->
                    Kpi(
                        "Accounts online", "${st.online}/${st.total}",
                        if (running) "in game, teleporting or loading" else "clients running now",
                        Ico.Users, m,
                        fraction = if (st.total > 0) st.online.toFloat() / st.total else 0f,
                        meterColor = if (st.total > 0 && st.online == st.total) Ok else Warn,
                    )
                },
                { m -> Kpi("Rejoins", "${st.rejoins}", "this monitoring session", Ico.Rotate, m) },
                { m ->
                    Kpi(
                        "RAM", "%.1f%%".format(ramPct), "${model.live.usedMb} / ${model.live.totalMb} MB",
                        Ico.Phone, m, fraction = ramPct / 100f, meterColor = loadColor(ramPct),
                    )
                },
                { m -> Kpi("CPU", "${model.live.cpuPct}%", "live", Ico.Activity, m, fraction = cpuPct / 100f, meterColor = loadColor(cpuPct)) },
            ),
        )

        Spacer(Modifier.height(20.dp))
        Section("Accounts", "${st.online} of ${st.total} online")
        Spacer(Modifier.height(10.dp))
        if (model.accounts.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("No accounts yet", color = Fg, fontSize = BODY)
                Spacer(Modifier.height(3.dp))
                Text("Open Accounts and scan this phone to add your clients.", color = Fg3, fontSize = META)
                Spacer(Modifier.height(12.dp))
                GhostButton("Open Accounts", Ico.Users, onClick = openAccounts)
            }
        } else {
            AccountList(model, model.accounts, manage = false)
        }
        Spacer(Modifier.height(24.dp))
    }
}
