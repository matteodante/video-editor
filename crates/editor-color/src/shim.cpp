// C ABI over the statically linked OpenColorIO 2.5.2 (`scripts/build-ocio-static*.sh`), called only from `ffi.rs`.
// Every entry point catches every C++ exception: an exception must never unwind into Rust. Strings handed back to
// Rust are allocated here with `malloc` and released through `ec_string_free`.

#include <OpenColorIO/OpenColorIO.h>

#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <mutex>
#include <sstream>
#include <stdexcept>
#include <string>
#include <vector>

namespace OCIO = OCIO_NAMESPACE;

struct ec_config {
    OCIO::ConstConfigRcPtr config;
    OCIO::ConstContextRcPtr context;
};

struct ec_processor {
    OCIO::ConstProcessorRcPtr processor;
    OCIO::ConstCPUProcessorRcPtr cpu;
};

namespace {

char * copy_string(const std::string & s) {
    char * out = static_cast<char *>(std::malloc(s.size() + 1));
    if (out) {
        std::memcpy(out, s.c_str(), s.size() + 1);
    }
    return out;
}

void quiet_once() {
    static std::once_flag once;
    std::call_once(once, [] {
        // Clear external OpenColorIO process environment overrides once before any config is loaded
        // or validated so a machine's shell environment can never alter or break a project's config.
        for (const char * name : {
                 "OCIO",
                 "OCIO_ACTIVE_DISPLAYS",
                 "OCIO_ACTIVE_VIEWS",
                 "OCIO_INACTIVE_COLORSPACES",
                 "OCIO_OPTIMIZATION_FLAGS",
                 "OCIO_USER_CATEGORIES",
                 "OCIO_LOGGING_LEVEL",
             }) {
            if (OCIO::IsEnvVariablePresent(name)) {
                OCIO::UnsetEnvVariable(name);
            }
        }
        OCIO::SetLoggingLevel(OCIO::LOGGING_LEVEL_NONE);
    });
}

template <typename F>
int guarded(char ** err, F && body) {
    try {
        quiet_once();
        body();
        return 0;
    } catch (const std::exception & e) {
        if (err) {
            *err = copy_string(e.what());
        }
    } catch (...) {
        if (err) {
            *err = copy_string("unknown OpenColorIO error");
        }
    }
    return 1;
}

int finish_processor(OCIO::ConstProcessorRcPtr processor, ec_processor ** out) {
    auto cpu = processor->getOptimizedCPUProcessor(OCIO::BIT_DEPTH_F32, OCIO::BIT_DEPTH_F32,
                                                   OCIO::OPTIMIZATION_LOSSLESS);
    *out = new ec_processor{processor, cpu};
    return 0;
}

// Builds an isolated config + context pair that ignores external process OCIO environment variables
// (`OCIO_INACTIVE_COLORSPACES`, arbitrary context env vars, etc.) so two machines always read the
// same config identically.
ec_config * isolate_config(const OCIO::ConstConfigRcPtr & raw) {
    auto editable = raw->createEditableCopy();
    // Re-applying the config's own YAML list via the API overrides any `OCIO_INACTIVE_COLORSPACES` env var.
    const char * inactive = raw->getInactiveColorSpaces();
    editable->setInactiveColorSpaces(inactive ? inactive : "");
    editable->setEnvironmentMode(OCIO::ENV_ENVIRONMENT_LOAD_PREDEFINED);

    auto ctx = OCIO::Context::Create();
    if (const char * wd = raw->getWorkingDir(); wd && *wd) {
        ctx->setWorkingDir(wd);
    }
    const int n_paths = raw->getNumSearchPaths();
    for (int i = 0; i < n_paths; ++i) {
        if (const char * sp = raw->getSearchPath(i); sp && *sp) {
            ctx->addSearchPath(sp);
        }
    }
    // Seed only the config's own declared environment defaults; never read process env vars.
    const int n_vars = raw->getNumEnvironmentVars();
    for (int i = 0; i < n_vars; ++i) {
        const char * name = raw->getEnvironmentVarNameByIndex(i);
        if (name && *name) {
            const char * def = raw->getEnvironmentVarDefault(name);
            ctx->setStringVar(name, def ? def : "");
        }
    }
    ctx->setEnvironmentMode(OCIO::ENV_ENVIRONMENT_LOAD_PREDEFINED);
    return new ec_config{editable, ctx};
}

// Parses OCIO's comma-separated `active_displays` / `active_views` string from the config itself
// (handling optional quoted entries that contain commas).
std::vector<std::string> parse_csv_names(const char * raw) {
    std::vector<std::string> out;
    if (!raw || !*raw) {
        return out;
    }
    std::string cur;
    bool in_quotes = false;
    auto flush = [&] {
        size_t start = 0;
        while (start < cur.size() && (cur[start] == ' ' || cur[start] == '\t')) {
            ++start;
        }
        size_t end = cur.size();
        while (end > start && (cur[end - 1] == ' ' || cur[end - 1] == '\t')) {
            --end;
        }
        if (end > start) {
            out.emplace_back(cur.substr(start, end - start));
        }
        cur.clear();
    };
    for (const char * p = raw; *p; ++p) {
        if (*p == '"') {
            in_quotes = !in_quotes;
        } else if (*p == ',' && !in_quotes) {
            flush();
        } else {
            cur.push_back(*p);
        }
    }
    flush();
    return out;
}

std::vector<std::string> filter_active_list(const std::vector<std::string> & all, const char * active_csv) {
    auto active = parse_csv_names(active_csv);
    if (active.empty()) {
        return all;
    }
    std::vector<std::string> filtered;
    for (const auto & want : active) {
        if (std::find(all.begin(), all.end(), want) != all.end() &&
            std::find(filtered.begin(), filtered.end(), want) == filtered.end()) {
            filtered.push_back(want);
        }
    }
    return filtered.empty() ? all : filtered;
}

}  // namespace

extern "C" {

const char * ec_version(void) {
    return OCIO::GetVersion();
}

void ec_string_free(char * s) {
    std::free(s);
}

int ec_config_from_file(const char * path, ec_config ** out, char ** err) {
    return guarded(err, [&] { *out = isolate_config(OCIO::Config::CreateFromFile(path)); });
}

int ec_config_from_yaml(const char * yaml, ec_config ** out, char ** err) {
    return guarded(err, [&] {
        std::istringstream in(yaml);
        *out = isolate_config(OCIO::Config::CreateFromStream(in));
    });
}

void ec_config_free(ec_config * config) {
    delete config;
}

int ec_config_validate(const ec_config * config, char ** err) {
    return guarded(err, [&] { config->config->validate(); });
}

int ec_config_serialize(const ec_config * config, char ** out, char ** err) {
    return guarded(err, [&] {
        std::ostringstream os;
        config->config->serialize(os);
        *out = copy_string(os.str());
    });
}

int ec_config_cache_id(const ec_config * config, char ** out, char ** err) {
    return guarded(err, [&] { *out = copy_string(config->config->getCacheID(config->context)); });
}

// kind 0: active colour spaces, 1: active displays (ignoring OCIO_ACTIVE_DISPLAYS),
// 2: active views of `display` (ignoring OCIO_ACTIVE_VIEWS). Names joined by '\n'.
int ec_config_names(const ec_config * config, int kind, const char * display, char ** out, char ** err) {
    return guarded(err, [&] {
        const auto & c = config->config;
        std::string joined;
        auto push = [&](const std::string & name) {
            if (!joined.empty()) {
                joined.push_back('\n');
            }
            joined += name;
        };
        if (kind == 0) {
            const int n = c->getNumColorSpaces(OCIO::SEARCH_REFERENCE_SPACE_ALL, OCIO::COLORSPACE_ACTIVE);
            for (int i = 0; i < n; ++i) {
                push(c->getColorSpaceNameByIndex(OCIO::SEARCH_REFERENCE_SPACE_ALL, OCIO::COLORSPACE_ACTIVE, i));
            }
        } else if (kind == 1) {
            std::vector<std::string> all;
            const int n = c->getNumDisplaysAll();
            for (int i = 0; i < n; ++i) {
                if (const char * d = c->getDisplayAll(i); d && *d) {
                    all.emplace_back(d);
                }
            }
            for (const auto & d : filter_active_list(all, c->getActiveDisplays())) {
                push(d);
            }
        } else if (kind == 2) {
            std::vector<std::string> all;
            auto append_views = [&](OCIO::ViewType vt) {
                const int n = c->getNumViews(vt, display);
                for (int i = 0; i < n; ++i) {
                    if (const char * v = c->getView(vt, display, i); v && *v) {
                        std::string s(v);
                        if (std::find(all.begin(), all.end(), s) == all.end()) {
                            all.push_back(std::move(s));
                        }
                    }
                }
            };
            append_views(OCIO::VIEW_DISPLAY_DEFINED);
            append_views(OCIO::VIEW_SHARED);
            for (const auto & v : filter_active_list(all, c->getActiveViews())) {
                push(v);
            }
        } else {
            throw std::runtime_error("unknown name list");
        }
        *out = copy_string(joined);
    });
}

// reference: 0 scene-referred, 1 display-referred. is_data: non-colour data.
// scene_linear: 1 when OpenColorIO reports the space as scene-linear (`encoding: scene-linear` or
// linear scene-referred transform), 0 otherwise (log, display-referred, data).
int ec_config_space_info(const ec_config * config, const char * name, int * reference, int * is_data,
                         int * scene_linear, char ** encoding, char ** err) {
    return guarded(err, [&] {
        auto space = config->config->getColorSpace(name);
        if (!space) {
            throw std::runtime_error(std::string("the config has no colour space `") + name + "`");
        }
        *reference = space->getReferenceSpaceType() == OCIO::REFERENCE_SPACE_DISPLAY ? 1 : 0;
        *is_data = space->isData() ? 1 : 0;
        *scene_linear = config->config->isColorSpaceLinear(name, OCIO::REFERENCE_SPACE_SCENE) ? 1 : 0;
        const char * enc = space->getEncoding();
        *encoding = copy_string(enc ? enc : "");
    });
}

int ec_processor_spaces(const ec_config * config, const char * src, const char * dst, ec_processor ** out,
                        char ** err) {
    return guarded(err, [&] {
        finish_processor(config->config->getProcessor(config->context, src, dst), out);
    });
}

int ec_processor_display_view(const ec_config * config, const char * src, const char * display, const char * view,
                              int inverse, ec_processor ** out, char ** err) {
    return guarded(err, [&] {
        auto transform = OCIO::DisplayViewTransform::Create();
        transform->setSrc(src);
        transform->setDisplay(display);
        transform->setView(view);
        const auto dir = inverse ? OCIO::TRANSFORM_DIR_INVERSE : OCIO::TRANSFORM_DIR_FORWARD;
        finish_processor(config->config->getProcessor(config->context, transform, dir), out);
    });
}

void ec_processor_free(ec_processor * processor) {
    delete processor;
}

int ec_processor_cache_id(const ec_processor * processor, char ** out, char ** err) {
    return guarded(err, [&] { *out = copy_string(processor->processor->getCacheID()); });
}

// Applies the processor in place to `pixels` packed RGB float triples.
int ec_processor_apply_rgb(const ec_processor * processor, float * rgb, size_t pixels, char ** err) {
    return guarded(err, [&] {
        if (pixels == 0) {
            return;
        }
        OCIO::PackedImageDesc desc(rgb, static_cast<long>(pixels), 1, 3);
        processor->cpu->apply(desc);
    });
}

}  // extern "C"
