package com.monke.tool

import android.content.ComponentName

/** Read-only foreground lookup. Never changes a task, focus, or activity. */
internal class DisplayFocus {
    private val modern = android.os.Build.VERSION.SDK_INT >= 29
    private val api = Class.forName(if (modern) "android.app.IActivityTaskManager" else "android.app.IActivityManager")
    private val service = Class.forName(if (modern) "android.app.ActivityTaskManager" else "android.app.ActivityManager")
        .getMethod("getService").invoke(null)!!
    private val stacks = api.methods.firstOrNull { it.name == "getAllRootTaskInfos" && it.parameterCount == 0 }
        ?: api.getMethod("getAllStackInfos")

    fun packages(): Map<Int, String> {
        val result = LinkedHashMap<Int, String>()
        val infos = stacks.invoke(service) as? List<*> ?: error("No task information")
        // Framework returns stacks in front-to-back order, per display.
        for (info in infos.filterNotNull()) {
            val c = info.javaClass
            val top = c.getField("topActivity").get(info) as? ComponentName ?: continue
            val display = c.getField("displayId").getInt(info)
            result.putIfAbsent(display, top.packageName)
        }
        return result
    }
}
