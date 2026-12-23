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
    else -> Ok
}

@Composable
internal fun DashboardPage(model: AppModel, openAccounts: () -> Unit) {
    val ctx = LocalContext.current
    val st = model.stat
    val running = model.running
    val compact = LocalWidthClass.current == WidthClass.Compact

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        val total = model.accounts.size
        val inGame = model.accounts.count { toneOf(it.status, running) == Tone.Ok }
        PageHeader(
            if (total == 0) "No accounts yet" else "$inGame of $total ${if (total == 1) "account" else "accounts"} in game",
            when {
                !running -> "Monitoring is off"
                st.rejoins == 0 -> "Monitoring for ${fmtSession(st.uptimeSecs)}"
                else -> "Monitoring for ${fmtSession(st.uptimeSecs)}, ${st.rejoins} ${if (st.rejoins == 1) "rejoin" else "rejoins"}"
            },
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
        Spacer(Modifier.height(12.dp))
        if (model.accounts.isNotEmpty()) {
            StateBar(model.accounts, running)
            Spacer(Modifier.height(14.dp))
        }

        Column {
            AnimatedVisibility(model.lastError.isNotEmpty() && !running) {
                Column {
                    Banner(Err, "Monitoring did not start", model.lastError)
                    Spacer(Modifier.height(8.dp))
                }
            }
            AnimatedVisibility(!model.rootOk) {
                Column {
                    Banner(
                        Err,
                        "Monke needs root access",
                        "Without it Monke can’t launch clients or read their logs. Allow Monke Tool in your root manager or the VSPhone root setting, then try again.\n${model.rootMsg}",
                        "Try again",
                    ) { model.retryRoot() }
                    Spacer(Modifier.height(10.dp))
                }
            }
            AnimatedVisibility(!model.overlayOk) {
                Column {
                    Banner(Warn, "Allow Monke to draw over other apps", "Needed for the landscape lock and floating client windows.", "Open settings") {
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
                    Banner(Warn, "Allow usage access", "Lets Monke see which app is on screen, for the focus guard.", "Open settings") {
                        val i = android.content.Intent(android.provider.Settings.ACTION_USAGE_ACCESS_SETTINGS)
                            .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK)
                        runCatching { ctx.startActivity(i) }
                    }
                    Spacer(Modifier.height(10.dp))
                }
            }
        }

        if (model.accounts.isEmpty()) {
            Card(Modifier.fillMaxWidth()) {
                Text("Sign in to Roblox in each client, then scan this phone to add them.", color = Fg2, fontSize = BODY)
                Spacer(Modifier.height(12.dp))
                GhostButton("Open Accounts", Ico.Users, onClick = openAccounts)
            }
        } else {
            AccountList(model, model.accounts, manage = false)
        }

        Spacer(Modifier.height(16.dp))
        val ramPct = model.live.ramPct10 / 10f
        val cpuPct = model.live.cpuPct.toFloat()
        AutoGrid(
            minItem = 150.dp,
            maxColumns = 2,
            spacing = 10.dp,
            items = listOf(
                { m ->
                    Kpi(
                        "RAM", "%.0f%%".format(ramPct),
                        "%.1f of %.1f GB used".format(model.live.usedMb / 1024f, model.live.totalMb / 1024f),
                        Ico.Phone, m, fraction = ramPct / 100f, meterColor = loadColor(ramPct),
                    )
                },
                { m -> Kpi("CPU", "${model.live.cpuPct}%", "", Ico.Activity, m, fraction = cpuPct / 100f, meterColor = loadColor(cpuPct)) },
            ),
        )
        Spacer(Modifier.height(24.dp))
    }
}
