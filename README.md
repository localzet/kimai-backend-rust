# Kimai Backend

Backend сервер для Kimai Aggregator на Rust.

## Возможности

- Многопользовательская система с аутентификацией через MIX ID
- Хранение всех данных пользователя в PostgreSQL
- Автоматическая синхронизация с Kimai по расписанию
- Интеграция с ML модулем для аналитики
- Синхронизация календарей (Google Calendar, Notion)
- Кэширование результатов ML в Redis
- История прогнозирований для обучения на ошибках

## Установка

1. Установите зависимости:
```bash
cargo build
```

2. Настройте переменные окружения (см. `.env.example`)

3. Создайте базу данных PostgreSQL:
```sql
CREATE DATABASE kimai_backend;
```

4. Запустите миграции (автоматически при старте)

5. Запустите сервер:
```bash
cargo run
```

## API

### Аутентификация

- `POST /api/auth/login` - Вход через MIX ID (автоматически создаёт пользователя если не существует)
- `POST /api/auth/register` - Регистрация через MIX ID (аналогично login)
- `POST /api/auth/refresh` - Обновление JWT токена через MIX ID токен
- `POST /api/auth/verify` - Проверка токена

### Timesheets

- `GET /api/timesheets` - Список таймшитов
- `GET /api/timesheets/:id` - Получить таймшит
- `POST /api/timesheets` - Создать таймшит

### Settings

- `GET /api/settings` - Получить настройки
- `PUT /api/settings` - Обновить настройки

### Sync

- `POST /api/sync/trigger` - Запустить синхронизацию
- `POST /api/sync/status` - Статус синхронизации

### ML

- `POST /api/ml/predict` - Получить прогноз ML

## Архитектура

- **API Layer** (`src/api/`) - REST API endpoints
- **Services** (`src/services/`) - Бизнес-логика
- **Models** (`src/models/`) - Модели данных
- **Sync** (`src/sync.rs`) - Фоновая синхронизация
- **Database** (`src/db.rs`) - Работа с БД

## Переменные окружения

- `DATABASE_URL` - URL PostgreSQL
- `REDIS_URL` - URL Redis
- `ML_SERVICE_URL` - URL ML сервиса
- `PORT` - Порт сервера (по умолчанию 3000)
- `MIX_ID_API_URL` - URL MIX ID API
- `MIX_ID_API_KEY` - API ключ MIX ID
- `JWT_SECRET` - Секретный ключ для JWT
- `MINIO_*` - Настройки MinIO (опционально)

## Docker

### Сборка образа

```bash
docker build -t kimai-backend:latest .
```

### Запуск через Docker

```bash
docker run -d \
  -p 3000:3000 \
  -e DATABASE_URL=postgresql://user:pass@host:5432/kimai_backend \
  -e REDIS_URL=redis://host:6379 \
  -e JWT_SECRET=your-secret-key \
  -e MIX_ID_API_URL=https://api.mix.id \
  -e MIX_ID_API_KEY=your-api-key \
  --name kimai-backend \
  kimai-backend:latest
```

## Лицензия

Copyright (C) 2025 Localzet Group

This program is free software: you can redistribute it and/or modify it under the terms of the GNU Affero General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version.
