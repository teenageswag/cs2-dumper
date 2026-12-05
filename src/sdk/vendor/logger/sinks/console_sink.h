#pragma once

#include "sink.h"

namespace log_core {

struct ConsoleSinkConfig {
  enum class TimeFormat {
    WithMilliseconds,
    WithoutMilliseconds,
  };

  bool auto_alloc = true;
  std::string title;
  uint16_t buffer_width = 120;
  uint16_t buffer_height = 30;

  // Kept for source compatibility. ConsoleSink no longer redirects or closes
  // the host process' standard streams.
  bool redirect_streams = false;
  bool enable_colors = true;
  bool enable_backgrounds = false;
  bool force_ansi = false;
  bool free_owned_console = true;
  bool modify_host_console = false;
  bool show_date = true;
  bool show_time = true;
  bool show_file = true;
  TimeFormat time_format = TimeFormat::WithMilliseconds;
  bool show_thread_name = true;
  bool show_thread_id = false;
};

class ConsoleSink final : public Sink {
public:
  explicit ConsoleSink(ConsoleSinkConfig config = {});
  ~ConsoleSink() override;

  ConsoleSink(const ConsoleSink &) = delete;
  ConsoleSink &operator=(const ConsoleSink &) = delete;

  void write(const LogMessage &message) override;
  void flush() override;
  bool is_console() const noexcept override { return true; }

private:
  ConsoleSinkConfig config_;
  bool owns_console_ = false;
  bool stdout_ansi_ = false, stderr_ansi_ = false;
  bool used_stdout_ = false, used_stderr_ = false;
  std::string buffer_;
  void release() noexcept;

#if defined(_WIN32)
  bool restore_standard_handles() noexcept;
  // Borrowed host handles saved before AllocConsole; never close them.
  void *old_stdin_handle_ = nullptr;
  void *old_stdout_handle_ = nullptr;
  void *old_stderr_handle_ = nullptr;
  // Exclusively owned CreateFileW handles; never store GetStdHandle results here.
  void *owned_stdout_handle_ = nullptr;
  void *owned_stderr_handle_ = nullptr;
#endif
};

} // namespace log_core

#include "console_sink_impl.h"
