package com.monke.tool

import android.content.ComponentName

/** Foreground lookup plus bounds restoration only on an explicit preview attach. Never changes focus. */
internal class DisplayFocus {
    private val modern = android.os.Build.VERSION.SDK_INT >= 29
    private val api = Class.forName(if (modern) "android.app.IActivityTaskManager" else "android.app.IActivityManager")
    private val service = Class.forName(if (modern) "android.app.ActivityTaskManager" else "android.app.ActivityManager")
        .getMethod("getService").invoke(null)!!
    private val stacks = api.methods.firstOrNull { it.name == "getAllRootTaskInfos" && it.parameterCount == 0 }
        ?: api.getMethod("getAllStackInfos")

    /** Only on an explicit preview attach/resume; never focuses or relaunches. */
    fun fitOwnedClient(pkg: String, display: Int, width: Int, height: Int) {
        if (display <= 0) return
        val infos = stacks.invoke(service) as? List<*> ?: return
        for (info in infos.filterNotNull()) {
            val c = info.javaClass
            if (c.getField("displayId").getInt(info) != display) continue
            val top = c.getField("topActivity").get(info) as? ComponentName ?: continue
            if (top.packageName != pkg) continue
            val tasks = c.getField("taskIds").get(info) as? IntArray ?: continue
            val id = tasks.lastOrNull() ?: continue
            api.methods.firstOrNull { it.name == "setTaskWindowingMode" && it.parameterCount == 3 }
                ?.invoke(service, id, 1, false) // fullscreen, never move to top
            api.methods.firstOrNull { it.name == "resizeTask" && it.parameterCount == 3 }
                ?.invoke(service, id, android.graphics.Rect(0, 0, width, height), 2)
            return
        }
    }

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
