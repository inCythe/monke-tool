package com.monke.tool

/** Recents animation bounds must never become permanent client crop geometry. */
internal fun stablePreviewArea(a: Area, width: Int, height: Int, floating: Boolean): Boolean {
    if (width <= 0 || height <= 0 || a.left < 0 || a.top < 0 || a.right > width || a.bottom > height) return false
    // Even a nearly full-size animation frame must not change the layout.
    if (a.left != 0 || a.right != width || a.bottom != height) return false
    // A floating title bar is allowed; miniatures and arbitrary Recents crops aren't.
    return a.h >= height * (if (floating) 0.65 else 0.8) && a.top < height * 0.35
}
