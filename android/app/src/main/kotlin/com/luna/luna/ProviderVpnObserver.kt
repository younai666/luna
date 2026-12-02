package com.luna.luna

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Handler
import android.os.Looper
import android.util.Log

internal class ProviderVpnObserver(context: Context) : AutoCloseable {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private var observing = false
    private val refresh = Runnable {
        if (observing) {
            val capabilities = connectivity.activeNetwork?.let(connectivity::getNetworkCapabilities)
            setVpnActive(capabilities?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true)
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

    init {
        try {
            System.loadLibrary("rust_lib_luna")
            connectivity.registerDefaultNetworkCallback(callback)
            observing = true
            refresh.run()
        } catch (error: UnsatisfiedLinkError) {
            Log.w("Luna", "Provider VPN routing could not initialize", error)
            if (observing) connectivity.unregisterNetworkCallback(callback)
            observing = false
        } catch (error: SecurityException) {
            Log.w("Luna", "Could not read the default network for provider DNS", error)
        }
    }

    override fun close() {
        if (!observing) return
        observing = false
        main.removeCallbacks(refresh)
        connectivity.unregisterNetworkCallback(callback)
        setVpnActive(false)
    }

    private external fun setVpnActive(active: Boolean)
}
