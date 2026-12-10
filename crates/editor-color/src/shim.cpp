// C ABI over the statically linked OpenColorIO 2.5.2 (`scripts/build-ocio-static*.sh`), called only from `ffi.rs`.
// Every entry point catches every C++ exception: an exception must never unwind into Rust. Strings handed back to
// Rust are allocated here with `malloc` and released through `ec_string_free`.

#include <OpenColorIO/OpenColorIO.h>

#include <cstdlib>
#include <cstring>
#include <exception>
#include <mutex>
#include <sstream>
#include <stdexcept>
#include <string>

namespace OCIO = OCIO_NAMESPACE;

struct ec_config {
    OCIO::ConstConfigRcPtr config;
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
    std::call_once(once, [] { OCIO::SetLoggingLevel(OCIO::LOGGING_LEVEL_NONE); });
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

}  // namespace

extern "C" {

const char * ec_version(void) {
    return OCIO::GetVersion();
}

void ec_string_free(char * s) {
    std::free(s);
}

int ec_config_from_file(const char * path, ec_config ** out, char ** err) {
    return guarded(err, [&] { *out = new ec_config{OCIO::Config::CreateFromFile(path)}; });
}

int ec_config_from_yaml(const char * yaml, ec_config ** out, char ** err) {
    return guarded(err, [&] {
        std::istringstream in(yaml);
        *out = new ec_config{OCIO::Config::CreateFromStream(in)};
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
    return guarded(err, [&] { *out = copy_string(config->config->getCacheID()); });
}

// kind 0: active colour spaces, 1: active displays, 2: views of `display`. Names joined by '\n'.
int ec_config_names(const ec_config * config, int kind, const char * display, char ** out, char ** err) {
    return guarded(err, [&] {
        const auto & c = config->config;
        std::string joined;
        auto push = [&](const char * name) {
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
            for (int i = 0; i < c->getNumDisplays(); ++i) {
                push(c->getDisplay(i));
            }
        } else if (kind == 2) {
            for (int i = 0; i < c->getNumViews(display); ++i) {
                push(c->getView(display, i));
            }
        } else {
            throw std::runtime_error("unknown name list");
        }
        *out = copy_string(joined);
    });
}

// reference: 0 scene-referred, 1 display-referred. is_data: the space holds non-colour data.
int ec_config_space_info(const ec_config * config, const char * name, int * reference, int * is_data,
                         char ** err) {
    return guarded(err, [&] {
        auto space = config->config->getColorSpace(name);
        if (!space) {
            throw std::runtime_error(std::string("the config has no colour space `") + name + "`");
        }
        *reference = space->getReferenceSpaceType() == OCIO::REFERENCE_SPACE_DISPLAY ? 1 : 0;
        *is_data = space->isData() ? 1 : 0;
    });
}

int ec_processor_spaces(const ec_config * config, const char * src, const char * dst, ec_processor ** out,
                        char ** err) {
    return guarded(err, [&] { finish_processor(config->config->getProcessor(src, dst), out); });
}

int ec_processor_display_view(const ec_config * config, const char * src, const char * display, const char * view,
                              int inverse, ec_processor ** out, char ** err) {
    return guarded(err, [&] {
        auto transform = OCIO::DisplayViewTransform::Create();
        transform->setSrc(src);
        transform->setDisplay(display);
        transform->setView(view);
        const auto dir = inverse ? OCIO::TRANSFORM_DIR_INVERSE : OCIO::TRANSFORM_DIR_FORWARD;
        finish_processor(config->config->getProcessor(transform, dir), out);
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
