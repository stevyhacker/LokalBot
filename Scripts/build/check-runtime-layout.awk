BEGIN {
    for (i = 1; i < ARGC; i++) {
        expected[ARGV[i] ":"] = ARGV[i]
    }
    ARGC = 1
}

function compatible(version,    actual, limit, i) {
    if (vendor == "llama") return ("v" version == "v" target)
    if (version !~ /^[0-9]+(\.[0-9]+)?(\.[0-9]+)?$/) return 0
    split(version, actual, ".")
    split(target, limit, ".")
    for (i = 1; i <= 3; i++) {
        if (actual[i] + 0 != limit[i] + 0) return actual[i] + 0 < limit[i] + 0
    }
    return 1
}

$0 in expected {
    file = expected[$0]
    seen[file]++
    rpath = 0
    next
}

$1 == "minos" { minimum[file] = $2 }
$1 == "cmd" { rpath = ($2 == "LC_RPATH") }
rpath && $1 == "path" {
    if ($2 == "@loader_path" || (vendor == "sherpa" && index($2, "@loader_path/") == 1)) valid_path[file] = 1
    rpath = 0
}

END {
    for (header in expected) {
        file = expected[header]
        if (seen[file] != 1 || !compatible(minimum[file])) {
            print "fetch-" vendor ": " file " has minimum macOS " minimum[file] ", expected " target (vendor == "sherpa" ? " or older" : "") > "/dev/stderr"
            failed = 1
        }
        if (!valid_path[file]) {
            print "fetch-" vendor ": " file " has no bundle-relative @loader_path rpath" > "/dev/stderr"
            failed = 1
        }
    }
    exit failed
}
