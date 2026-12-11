# Classes and members found by name rather than by reference.

# Shizuku starts the engine by class name in its own process.
-keep class io.github.massiveadam.massiveeq.EngineService {
    <init>(...);
}

# The Rust library exports Java_io_github_massiveadam_massiveeq_Native_*.
-keep class io.github.massiveadam.massiveeq.Native {
    native <methods>;
}

# Keep line numbers so crash reports stay readable.
-keepattributes SourceFile,LineNumberTable
-renamesourcefileattribute SourceFile
