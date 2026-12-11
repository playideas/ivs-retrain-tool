import multiprocessing
import sys

# PyInstaller exe에서 학습 데이터 로더가 하위 프로세스를 띄울 때 필요하다(하위 프로세스면 여기서 끝난다).
multiprocessing.freeze_support()

# 앱(Rust)은 stdout·stderr를 UTF-8로 읽는다. exe는 build_worker.spec의 UTF-8 모드로 이미 UTF-8이지만,
# 어떤 방식으로 실행돼도 ANSI 코드 페이지(cp949)로 쓰지 않도록 한 번 더 맞춘다.
for _stream in (sys.stdout, sys.stderr):
    try:
        _stream.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError):
        pass

if "--train" in sys.argv[1:]:
    from ivs_worker.train import main as train_main

    sys.exit(train_main())

from ivs_worker.main import main

main()
