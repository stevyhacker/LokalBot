package me.dotenv.lokalbot.companion.sync

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.ListenableWorker
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit
import me.dotenv.lokalbot.companion.CompanionApp
import me.dotenv.lokalbot.companion.data.SyncFailure
import me.dotenv.lokalbot.companion.data.UploadOutcome

class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val container = (applicationContext as CompanionApp).container
        return runSyncWork(
            isStopped = ::isStopped,
            isNetworkAllowed = { isUnmeteredOrVpn(applicationContext) },
            sync = { container.syncInBackground() },
        )
    }

    companion object {
        private const val WORK_NAME = "lokalbot-sync"
        internal val PERIODIC_POLICY = ExistingPeriodicWorkPolicy.KEEP

        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<SyncWorker>(30, TimeUnit.MINUTES)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(WORK_NAME, PERIODIC_POLICY, request)
        }

        fun cancel(context: Context) {
            WorkManager.getInstance(context).cancelUniqueWork(WORK_NAME)
        }

        fun isUnmeteredOrVpn(context: Context): Boolean {
            val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return false
            val capabilities = connectivity.getNetworkCapabilities(connectivity.activeNetwork) ?: return false
            return capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ||
                capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        }

        internal suspend fun runSyncWork(
            isStopped: () -> Boolean,
            isNetworkAllowed: () -> Boolean,
            sync: suspend () -> Unit,
        ): ListenableWorker.Result {
            if (isStopped() || !isNetworkAllowed()) return ListenableWorker.Result.success()
            sync()
            return ListenableWorker.Result.success()
        }
    }
}

class UploadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val container = (applicationContext as CompanionApp).container
        return runUploadWork(
            isStopped = ::isStopped,
            isNetworkAllowed = { SyncWorker.isUnmeteredOrVpn(applicationContext) },
            upload = { container.uploadInBackground() },
        )
    }

    companion object {
        private const val WORK_NAME = "lokalbot-upload"
        internal val WORK_POLICY = ExistingWorkPolicy.APPEND_OR_REPLACE

        fun enqueue(context: Context) {
            val request = OneTimeWorkRequestBuilder<UploadWorker>()
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(WORK_NAME, WORK_POLICY, request)
        }

        fun cancel(context: Context) {
            WorkManager.getInstance(context).cancelUniqueWork(WORK_NAME)
        }

        fun shouldRetry(outcome: UploadOutcome): Boolean = when (outcome) {
            is UploadOutcome.Finished -> outcome.waiting > 0
            is UploadOutcome.Failed -> outcome.reason != SyncFailure.Revoked && outcome.reason != SyncFailure.NotPaired
        }

        internal suspend fun runUploadWork(
            isStopped: () -> Boolean,
            isNetworkAllowed: () -> Boolean,
            upload: suspend () -> UploadOutcome,
        ): ListenableWorker.Result {
            if (isStopped() || !isNetworkAllowed()) return ListenableWorker.Result.retry()
            val outcome = upload()
            if (isStopped()) return ListenableWorker.Result.retry()
            return if (shouldRetry(outcome)) ListenableWorker.Result.retry() else ListenableWorker.Result.success()
        }
    }
}
