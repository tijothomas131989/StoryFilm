# R8 drops Kotlin library code StoryFilm never calls.
# Our own classes stay whole: Rust calls StoryFilmApp.bridge by name
# through JNI, and the manifest and crash screens name the activities.
-keep class app.storyfilm.** { *; }
# Readable names in crash reports.
-dontobfuscate
