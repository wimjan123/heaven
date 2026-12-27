// In-process Slang compiler loaded dynamically from the SDK's libslang-compiler.so.
// Keeps one IGlobalSession per worker thread so the standard library is loaded once per process
// and precompiled .slang-module files skip re-typechecking unchanged imports.

#include <slang.h>
#include <slang-com-ptr.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <mutex>
#include <string>
#include <vector>

namespace {

using CreateGlobalSessionFn = SlangResult (*)(SlangInt apiVersion, slang::IGlobalSession** out);

std::mutex g_lib_mutex;
CreateGlobalSessionFn g_create = nullptr;

CreateGlobalSessionFn load_slang(const char* lib_path) {
    std::lock_guard<std::mutex> lock(g_lib_mutex);
    if (g_create) return g_create;
    void* handle = dlopen(lib_path, RTLD_NOW | RTLD_LOCAL);
    if (!handle) return nullptr;
    g_create = reinterpret_cast<CreateGlobalSessionFn>(dlsym(handle, "slang_createGlobalSession"));
    return g_create;
}

char* dup_text(const std::string& text) {
    char* out = static_cast<char*>(std::malloc(text.size() + 1));
    if (out) std::memcpy(out, text.c_str(), text.size() + 1);
    return out;
}

} // namespace

extern "C" {

void* heaven_slang_open(const char* lib_path) {
    auto create = load_slang(lib_path);
    if (!create) return nullptr;
    slang::IGlobalSession* global = nullptr;
    if (SLANG_FAILED(create(SLANG_API_VERSION, &global))) return nullptr;
    return global;
}

void heaven_slang_close(void* handle) {
    if (handle) static_cast<slang::IGlobalSession*>(handle)->release();
}

void heaven_slang_free(void* ptr) {
    std::free(ptr);
}

// Returns 0 on success. Writes any newly compiled imported modules to `<mod_dir>/<rel>.slang-module.<tag>`
// and lists their `<rel>` names (newline-separated) in `*out_written` so Rust can stamp and commit them.
int heaven_slang_compile(
    void* handle,
    const char* const* search_dirs,
    size_t search_dir_count,
    const char* mod_dir,
    const char* tag,
    const char* module_name,
    const char* entry_name,
    const char* const* define_keys,
    const char* const* define_vals,
    size_t define_count,
    int opt_level,
    uint8_t** out_spv,
    size_t* out_spv_len,
    char** out_diag,
    char** out_written
) {
    *out_spv = nullptr;
    *out_spv_len = 0;
    *out_diag = nullptr;
    *out_written = nullptr;

    auto* global = static_cast<slang::IGlobalSession*>(handle);
    if (!global) {
        *out_diag = dup_text("slang global session is null");
        return 1;
    }

    slang::TargetDesc target = {};
    target.format = SLANG_SPIRV;
    target.profile = global->findProfile("spirv_1_6");

    std::vector<slang::CompilerOptionEntry> opts;
    auto add_int = [&](slang::CompilerOptionName name, int val) {
        slang::CompilerOptionEntry e = {};
        e.name = name;
        e.value.kind = slang::CompilerOptionValueKind::Int;
        e.value.intValue0 = val;
        opts.push_back(e);
    };
    auto add_str = [&](slang::CompilerOptionName name, const char* s) {
        slang::CompilerOptionEntry e = {};
        e.name = name;
        e.value.kind = slang::CompilerOptionValueKind::String;
        e.value.stringValue0 = s;
        opts.push_back(e);
    };

    add_int(slang::CompilerOptionName::Optimization, opt_level);
    add_int(slang::CompilerOptionName::GLSLForceScalarLayout, 1);
    add_int(slang::CompilerOptionName::MatrixLayoutRow, 1);
    add_int(slang::CompilerOptionName::DefaultImageFormatUnknown, 1);
    add_int(slang::CompilerOptionName::IgnoreCapabilities, 1);
    add_str(slang::CompilerOptionName::DisableWarning, "41012");
    add_str(slang::CompilerOptionName::DisableWarning, "39001");

    std::vector<slang::PreprocessorMacroDesc> macros;
    macros.reserve(define_count);
    for (size_t i = 0; i < define_count; i++) {
        macros.push_back({ define_keys[i], define_vals[i] });
    }

    std::vector<const char*> paths;
    paths.reserve(search_dir_count + 1);
    if (mod_dir && mod_dir[0]) paths.push_back(mod_dir);
    for (size_t i = 0; i < search_dir_count; i++) {
        if (search_dirs[i] && search_dirs[i][0]) paths.push_back(search_dirs[i]);
    }
    slang::SessionDesc desc = {};
    desc.targets = &target;
    desc.targetCount = 1;
    desc.searchPaths = paths.empty() ? nullptr : paths.data();
    desc.searchPathCount = static_cast<SlangInt>(paths.size());
    desc.preprocessorMacros = macros.empty() ? nullptr : macros.data();
    desc.preprocessorMacroCount = static_cast<SlangInt>(macros.size());
    desc.compilerOptionEntries = opts.data();
    desc.compilerOptionEntryCount = static_cast<uint32_t>(opts.size());

    Slang::ComPtr<slang::ISession> session;
    if (SLANG_FAILED(global->createSession(desc, session.writeRef()))) {
        *out_diag = dup_text("slang createSession failed");
        return 1;
    }

    std::string diag_text;
    auto append_diag = [&](slang::IBlob* blob) {
        if (blob && blob->getBufferSize() > 0) {
            diag_text.append(static_cast<const char*>(blob->getBufferPointer()), blob->getBufferSize());
        }
    };

    Slang::ComPtr<slang::IBlob> diag;
    slang::IModule* mod = session->loadModule(module_name, diag.writeRef());
    append_diag(diag);
    if (!mod) {
        *out_diag = dup_text(diag_text.empty() ? "failed to load shader module" : diag_text);
        return 1;
    }

    // Save imported modules that do not yet have a cached .slang-module in mod_dir.
    if (mod_dir && mod_dir[0] && tag && tag[0]) {
        std::string written;
        SlangInt count = session->getLoadedModuleCount();
        for (SlangInt i = 0; i < count; i++) {
            slang::IModule* m = session->getLoadedModule(i);
            if (!m) continue;
            const char* name = m->getName();
            if (!name || !name[0] || std::strcmp(name, module_name) == 0) continue;
            std::string rel(name);
            for (char& c : rel) {
                if (c == '.') c = '/';
            }
            std::string final_path = std::string(mod_dir) + "/" + rel + ".slang-module";
            if (FILE* f = std::fopen(final_path.c_str(), "rb")) {
                std::fclose(f);
                continue;
            }
            std::string tmp_path = final_path + "." + tag;
            if (SLANG_SUCCEEDED(m->writeToFile(tmp_path.c_str()))) {
                written += rel;
                written += '\n';
            }
        }
        if (!written.empty()) {
            *out_written = dup_text(written);
        }
    }

    Slang::ComPtr<slang::IEntryPoint> ep;
    if (SLANG_FAILED(mod->findEntryPointByName(entry_name, ep.writeRef())) || !ep) {
        *out_diag = dup_text(diag_text.empty() ? std::string("entry point not found: ") + entry_name : diag_text);
        return 1;
    }

    slang::IComponentType* comps[2] = { mod, ep };
    Slang::ComPtr<slang::IComponentType> prog;
    diag = nullptr;
    if (SLANG_FAILED(session->createCompositeComponentType(comps, 2, prog.writeRef(), diag.writeRef()))) {
        append_diag(diag);
        *out_diag = dup_text(diag_text.empty() ? "createCompositeComponentType failed" : diag_text);
        return 1;
    }
    append_diag(diag);

    Slang::ComPtr<slang::IComponentType> linked;
    diag = nullptr;
    if (SLANG_FAILED(prog->link(linked.writeRef(), diag.writeRef()))) {
        append_diag(diag);
        *out_diag = dup_text(diag_text.empty() ? "slang link failed" : diag_text);
        return 1;
    }
    append_diag(diag);

    Slang::ComPtr<slang::IBlob> spv;
    diag = nullptr;
    if (SLANG_FAILED(linked->getEntryPointCode(0, 0, spv.writeRef(), diag.writeRef())) || !spv) {
        append_diag(diag);
        *out_diag = dup_text(diag_text.empty() ? "slang getEntryPointCode failed" : diag_text);
        return 1;
    }
    append_diag(diag);

    size_t len = spv->getBufferSize();
    uint8_t* buf = static_cast<uint8_t*>(std::malloc(len));
    if (!buf) {
        *out_diag = dup_text("out of memory");
        return 1;
    }
    std::memcpy(buf, spv->getBufferPointer(), len);
    *out_spv = buf;
    *out_spv_len = len;
    if (!diag_text.empty()) {
        *out_diag = dup_text(diag_text);
    }
    return 0;
}

} // extern "C"
