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
) {
    val name: String get() = user ?: "No account"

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
    (accounts.map { Client(it.pkg, it.user, it.status, it.open, it.outside, it.fps) } + others).sortedBy { it.pkg }

internal fun toneOf(c: Client, running: Boolean): Tone = when (c.mode) {
    ClientMode.SignedOut, ClientMode.SignedOutClosed -> Tone.Idle
    else -> toneOf(c.status, running)
}
