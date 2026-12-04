package com.luna.luna

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Handler
import android.os.Looper
import android.util.Log

internal class ProviderVpnObserver(
    context: Context,
    registerCallback: Boolean = true
) : AutoCloseable {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private var observing = false
    private val refresh = Runnable {
        if (observing) {
            syncNow()
        }
    }
    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = scheduleRefresh()
        override fun onLost(network: Network) = scheduleRefresh()
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            scheduleRefresh()
        }
    }

    private fun scheduleRefresh() {
        main.removeCallbacks(refresh)
        main.post(refresh)
    }

    fun syncNow() {
        try {
            val capabilities = connectivity?.activeNetwork?.let(connectivity::getNetworkCapabilities)
            setVpnActive(capabilities?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true)
        } catch (_: SecurityException) {
            // Ignore if network state cannot be inspected.
        }
    }

    init {
        try {
            System.loadLibrary("rust_lib_luna")
            if (registerCallback) {
                connectivity?.registerDefaultNetworkCallback(callback)
                observing = true
                refresh.run()
            } else {
                syncNow()
            }
        } catch (error: UnsatisfiedLinkError) {
            Log.w("Luna", "Provider VPN routing could not initialize", error)
            if (observing) connectivity?.unregisterNetworkCallback(callback)
            observing = false
        } catch (error: SecurityException) {
            Log.w("Luna", "Could not read the default network for provider DNS", error)
        }
    }

    override fun close() {
        if (!observing) return
        observing = false
        main.removeCallbacks(refresh)
        connectivity?.unregisterNetworkCallback(callback)
        if (!LunaDetachedTaskCoordinator.hasActiveTasks()) {
            setVpnActive(false)
        }
    }

    private external fun setVpnActive(active: Boolean)

    companion object {
        @Volatile
        private var oneShotHelper: ProviderVpnObserver? = null

        fun syncVpnStateOnce(context: Context) {
            val helper = oneShotHelper ?: synchronized(this) {
                oneShotHelper ?: ProviderVpnObserver(
                    context.applicationContext,
                    registerCallback = false
                ).also { oneShotHelper = it }
            }
            helper.syncNow()
        }
    }
}
