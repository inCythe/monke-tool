package com.monke.tool

/** What can be done with a client right now. */
internal enum class ClientMode { InUse, Closed, Blocked, SignedOut, SignedOutClosed }

/** One Roblox client on this phone, with or without an account. */
internal data class Client(
    val pkg: String,
    val user: String?,
    val status: String,
    val open: Boolean,
    /** On the phone's own screen, although it has one inside Monke. */
    val outside: Boolean = false,
    /** What the game really runs at, measured by the executor's script; 0 = not known. */
    val fps: Int = 0,
    /** Monitoring looks after it right now. */
    val watched: Boolean = false,
) {
    /** What the screen calls it. */
    val name: String get() = if (user == null) "No account" else if (Style.skin.hideNames) "Account $letter" else user

    /** A, B, … for the clones `free.nokaA`, `free.nokaB`, …; else the first letter of the last part. */
    val letter: String
        get() = CLONE.find(pkg)?.groupValues?.get(1) ?: pkg.substringAfterLast('.').take(1).uppercase()

    val mode: ClientMode
        get() = when {
            user == null -> if (status == "Closed") ClientMode.SignedOutClosed else ClientMode.SignedOut
            status in BLOCKED -> ClientMode.Blocked
            !open && (status == "Offline" || status == "Idle") -> ClientMode.Closed
            else -> ClientMode.InUse
        }

    /** Open, or on its way: a client that is being launched can be closed too. */
    val isOpen: Boolean get() = open || mode == ClientMode.InUse

    /** "Open" is Roblox without a game, so there is nothing to join again. */
    val joinLabel: String get() = if (status == "Open") "Join" else "Rejoin"

    companion object {
        private val CLONE = Regex("[a-z]([A-Z])$")

        /** Roblox does not let the account play. */
        private val BLOCKED = setOf("Banned", "Locked", "Login expired")
    }
}

/** Everything on the phone, in the order of their letters. */
internal fun clientsOf(accounts: List<Acc>, others: List<Client>): List<Client> =
    (accounts.map { Client(it.pkg, it.user, it.status, it.open, it.outside, it.fps, it.watched) } + others).sortedBy { it.pkg }
        .also { all -> all.forEach { c -> c.user?.let { HiddenNames.know(it, c.letter) } } }

/** Takes account names out of texts from the engine, also those of accounts that are gone since. */
internal object HiddenNames {
    private var letters = emptyMap<String, String>()
    private var pattern: Regex? = null

    @Synchronized
    fun know(user: String, letter: String) {
        if (user.isBlank() || letters[user.lowercase()] == letter) return
        letters = letters + (user.lowercase() to letter)
        // Not inside a longer name; "_" may be next to it, as in file names.
        val any = letters.keys.sortedByDescending { it.length }.joinToString("|") { Regex.escape(it) }
        pattern = Regex("(?<![A-Za-z0-9])(?:$any)(?![A-Za-z0-9])", RegexOption.IGNORE_CASE)
    }

    @Synchronized
    fun hide(text: String): String = pattern?.replace(text) { "Account ${letters[it.value.lowercase()]}" } ?: text
}

/** A text as the screen may show it. */
internal fun shownText(text: String): String = if (Style.skin.hideNames) HiddenNames.hide(text) else text

internal fun toneOf(c: Client, running: Boolean): Tone = when (c.mode) {
    ClientMode.SignedOut, ClientMode.SignedOutClosed -> Tone.Idle
    else -> toneOf(c.status, running)
}
