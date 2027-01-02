plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
    alias(libs.plugins.roborazzi)
}

val sampleLibrary = rootProject.layout.projectDirectory.file("../protocol/fixtures/sample-library.json")
val summaryLibraries = rootProject.layout.projectDirectory.dir("../../Vendor/phone-summary/android")

abstract class BuildPhoneSummary @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:InputDirectory
    @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: DirectoryProperty

    @get:InputFile
    @get:PathSensitive(PathSensitivity.ABSOLUTE)
    abstract val ndkProperties: RegularFileProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun build() {
        val output = outputDir.get().asFile
        exec.exec {
            commandLine("bash", sources.file("build.sh").get().asFile, "arm64-v8a", "x86_64")
            environment("ANDROID_NDK_HOME", ndkProperties.get().asFile.parent)
            environment("SUMMARY_ANDROID_OUT", output)
            environment("EMULATOR_AVX", "OFF")
        }
        for (abi in listOf("arm64-v8a", "x86_64")) {
            check(output.resolve("$abi/liblb_summary.so").length() > 0)
        }
    }
}

val summaryNdk = listOf("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "ANDROID_NDK_LATEST_HOME")
    .map { name -> providers.environmentVariable(name).filter { it.isNotBlank() }.map { File(it) } }
    .reduce { first, next -> first.orElse(next) }
    .orElse(androidComponents.sdkComponents.sdkDirectory.map { sdk ->
        sdk.dir("ndk").asFile.listFiles().orEmpty()
            .filter { it.resolve("source.properties").isFile }
            .maxByOrNull { it.name.split('.').joinToString(".") { part -> part.padStart(10, '0') } }
            ?: error("Install the Android NDK or set ANDROID_NDK_HOME")
    })

val buildReleaseSummary = tasks.register<BuildPhoneSummary>("buildReleaseSummary") {
    sources.set(rootProject.layout.projectDirectory.dir("../summary"))
    ndkProperties.set(layout.file(summaryNdk.map { it.resolve("source.properties") }))
}

abstract class CopySampleLibrary : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val source: RegularFileProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @TaskAction
    fun copy() {
        val target = outputDir.get().asFile.resolve("sample-library.json")
        target.parentFile.mkdirs()
        source.get().asFile.copyTo(target, overwrite = true)
    }
}

val copySampleLibrary = tasks.register<CopySampleLibrary>("copySampleLibrary") {
    source.set(sampleLibrary)
}

android {
    namespace = "me.dotenv.lokalbot.companion"
    compileSdk {
        version = release(37) {
            minorApiLevel = 1
        }
    }

    defaultConfig {
        applicationId = "me.dotenv.lokalbot.companion"
        minSdk = 29
        targetSdk = 36
        versionCode = 82
        versionName = "0.18.0"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += setOf("arm64-v8a", "x86_64") }
    }

    sourceSets.getByName("debug").jniLibs.directories.add(summaryLibraries.asFile.path)

    buildTypes {
        debug {
            val built = listOf("arm64-v8a", "x86_64").all { summaryLibraries.file("$it/liblb_summary.so").asFile.exists() }
            buildConfigField("boolean", "PHONE_SUMMARY", built.toString())
        }
        release {
            buildConfigField("boolean", "PHONE_SUMMARY", "true")
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    testOptions {
        unitTests {
            isIncludeAndroidResources = true
            all {
                it.systemProperty("lokalbot.sampleLibrary", sampleLibrary.asFile.absolutePath)
                it.systemProperty("robolectric.pixelCopyRenderMode", "hardware")
                it.maxHeapSize = "4g"
                it.jvmArgs("--add-opens=java.base/jdk.internal.access=ALL-UNNAMED", "--add-opens=java.base/java.io=ALL-UNNAMED")
            }
        }
    }

    lint {
        abortOnError = true
        warningsAsErrors = false
        checkDependencies = true
        disable += setOf("GradleDependency", "NewerVersionAvailable", "AndroidGradlePluginVersion")
        disable += "OldTargetApi"
    }

    bundle {
        language {
            enableSplit = false
        }
    }

    packaging {
        resources.excludes += setOf("/META-INF/{AL2.0,LGPL2.1}", "/META-INF/versions/9/OSGI-INF/MANIFEST.MF")
    }
}

androidComponents {
    onVariants(selector().withBuildType("release")) { variant ->
        checkNotNull(variant.sources.jniLibs).addGeneratedSourceDirectory(buildReleaseSummary, BuildPhoneSummary::outputDir)
    }
    onVariants { variant ->
        variant.sources.assets?.addStaticSourceDirectory("../../licenses")
        variant.sources.assets?.addGeneratedSourceDirectory(copySampleLibrary, CopySampleLibrary::outputDir)
    }
}

kotlin {
    jvmToolchain(21)
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
        optIn.addAll(
            "androidx.compose.material3.ExperimentalMaterial3Api",
            "androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi",
            "androidx.compose.foundation.layout.ExperimentalLayoutApi",
        )
    }
}

roborazzi {
    outputDir.set(layout.projectDirectory.dir("src/test/screenshots"))
}

dependencies {
    implementation(project(":sync"))

    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.fragment.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.datastore.preferences)
    implementation(libs.androidx.window)
    implementation(libs.androidx.work.runtime.ktx)
    implementation(libs.androidx.biometric)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
    implementation(libs.androidx.camera.view)
    implementation(libs.androidx.camera.mlkit.vision)
    implementation(libs.mlkit.barcode.scanning)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.compose.material3.navigation.suite)
    implementation(libs.androidx.compose.material3.adaptive)
    implementation(libs.androidx.compose.material3.adaptive.layout)
    implementation(libs.androidx.compose.material3.adaptive.navigation)
    debugImplementation(libs.androidx.compose.ui.tooling)
    debugImplementation(libs.androidx.compose.ui.test.manifest)

    implementation(libs.kotlinx.serialization.json)
    implementation(libs.kotlinx.coroutines.android)

    testImplementation(libs.junit)
    testImplementation(libs.truth)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)
    testImplementation(libs.roborazzi.junit.rule)
    testImplementation(libs.androidx.test.core)
    testImplementation(libs.androidx.test.ext.junit)
    testImplementation(platform(libs.androidx.compose.bom))
    testImplementation(libs.androidx.compose.ui.test.junit4)
}
